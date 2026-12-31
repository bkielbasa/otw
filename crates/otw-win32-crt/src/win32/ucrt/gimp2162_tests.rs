//! `wcrtomb_s` (#2165) against what Windows answered (`reg2162.c`
//! `wcrtomb_s-*`, `testdata/reg2162-windows.txt`; the 32-bit run printed
//! the same): a 64-bit caller with its pointers above 4 GiB, and a 32-bit
//! one.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::nt6::testing::{High, Sparse};

const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/reg2162-windows.txt");

fn run(ctx: &ApiContext, m: &mut dyn GuestMemory, name: &str, args: &[u64]) -> u64 {
    let outcome = call(ctx, m, name, args).unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value)) & if m.ptr_size() == 4 { 0xFFFF_FFFF } else { u64::MAX }
}

fn errno(ctx: &ApiContext, m: &mut dyn GuestMemory) -> u32 {
    let block = errno_block(ctx, m);
    m.read_u32(block).unwrap_or(0)
}

/// `wcrtomb_s(&done, out, size, unit, &state)` as the probe prints it:
/// `ret=R done=D` and the four bytes of `out` (filled with '#' first).
fn one(ctx: &ApiContext, m: &mut dyn GuestMemory, at: u64, done: bool, out: bool, size: u64, unit: u16) -> (i64, i64, String) {
    let (count, buffer, state) = (at, at + 0x100, at + 0x200);
    let _ = m.write_bytes_at(buffer, b"####");
    let _ = m.write_bytes_at(count, &[0x77; 8]);
    let _ = m.write_bytes_at(state, &[0; 8]);
    set_errno(ctx, m, 0);
    let ret = run(ctx, m, "wcrtomb_s", &[if done { count } else { 0 }, if out { buffer } else { 0 }, size, u64::from(unit), state]);
    let given = if m.ptr_size() == 4 { i64::from(m.read_u32_at(count).unwrap() as i32) } else { m.read_u64_at(count).unwrap() as i64 };
    let shown = m.read_bytes_at(buffer, 4).unwrap().iter().map(|b| format!("{b:02X}")).collect();
    (ret as i64, given, shown)
}

fn replay(ctx: &ApiContext, m: &mut dyn GuestMemory, at: u64, tag: &str) -> usize {
    let mut replayed = 0;
    for line in WINDOWS.lines().filter_map(|l| l.strip_prefix(&format!("wcrtomb_s-{tag} "))) {
        let field = |key: &str| line.split(' ').find_map(|f| f.strip_prefix(key));
        let case = line.split(' ').next().unwrap();
        let (got_ret, got_done, got_out) = match case {
            "small" => one(ctx, m, at, true, true, 1, 0x20AC),
            "nullout" => one(ctx, m, at, true, false, 0, 0x20AC),
            "nulldone" => one(ctx, m, at, false, true, 8, 0x41),
            "nullstate" | "zero" => one(ctx, m, at, true, true, if case == "zero" { 0 } else { 8 }, 0x41),
            unit => {
                let (ret, done, out) = one(ctx, m, at, true, true, 8, u16::from_str_radix(unit, 16).unwrap());
                assert_eq!(errno(ctx, m).to_string(), field("errno=").unwrap(), "{tag}: {line}");
                (ret, done, out)
            }
        };
        assert_eq!(got_ret.to_string(), field("ret=").unwrap(), "{tag}: {line}");
        if let Some(done) = field("done=") {
            assert_eq!(got_done.to_string(), done, "{tag}: {line}");
        }
        if let Some(out) = field("out=") {
            assert_eq!(&got_out[..out.len()], out, "{tag}: {line}");
        }
        replayed += 1;
    }
    replayed
}

#[test]
fn wcrtomb_s_converts_as_windows_in_c_and_utf_8() {
    let check = |ctx: &ApiContext, m: &mut dyn GuestMemory, at: u64| {
        assert_eq!(replay(ctx, m, at, "C"), 11);
        let name = at + 0x800;
        let _ = m.write_bytes_at(name, b".UTF-8\0");
        assert_ne!(run(ctx, m, "setlocale", &[0, name]), 0);
        assert_eq!(replay(ctx, m, at, "utf8"), 11);
    };
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut high = High::new();
    check(&ctx, &mut high, 0x8_0000_0000);
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| high.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
    let ctx = ApiContext::default();
    check(&ctx, &mut Sparse::new(4), 0x7000_0000);
}
