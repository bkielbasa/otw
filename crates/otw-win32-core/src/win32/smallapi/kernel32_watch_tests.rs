//! Memory whose writes are to be watched is refused, and any other is
//! answered as on Windows (`kern2260 watch`, #2260).

use super::*;
use crate::kernel::{
    pe::ImportName,
    syscall::{Args, SystemCalls},
};
use crate::win32::gdi::dib_view_tests::Views;

const WINDOWS: &str = include_str!("../testdata/kern2260-windows.txt");
const ADDRESSES: u64 = 0x3000;
const COUNT: u64 = 0x3800;
const GRANULARITY: u64 = 0x3810;

fn call(ctx: &ApiContext, m: &mut Views, name: &str, args: &[u64]) -> (u64, u32) {
    let x64 = m.ptr_size() == 8;
    let args = if x64 { Args::new(args.to_vec(), true) } else { Args::narrow(&args.iter().map(|&a| a as u32).collect::<Vec<_>>()) };
    ctx.set_thread_error(m, x64, 0xBEEF);
    let outcome = SystemCalls::call(ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}"));
    let error = ctx.shared.borrow().last_error;
    // (A UINT's upper half says nothing.)
    let value = if name.ends_with("Watch") { u64::from(outcome.value) } else { outcome.wide.unwrap_or(u64::from(outcome.value)) };
    (value, error)
}

#[test]
fn an_allocation_to_be_watched_fails_and_others_are_not_watched() {
    for x64 in [true, false] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        let mut m = Views::new(if x64 { 8 } else { 4 });
        // The probe of the .NET runtimes, one above 4 GiB, and the types
        // that are wrong on Windows too (0x201000 in a 64-bit process).
        let mut asked = vec![(0x1_0000, 0x20_2000, 50), (0x1000, 0x20_3000, 50), (0x1_0000, 0x30_3000, 50), (0x1000, 0x20_0000, 87), (0x1000, 0x20_1000, if x64 { 87 } else { 50 })];
        if x64 {
            asked.push((0x1_0000_0000, 0x20_2000, 50));
        }
        for (size, kind, error) in asked {
            assert_eq!(call(&ctx, &mut m, "VirtualAlloc", &[0, size, kind, 4]), (0, error), "{kind:#x}");
        }
        let (at, error) = call(&ctx, &mut m, "VirtualAlloc", &[0, 0x4000, 0x3000, 4]);
        assert!(at != 0 && error == 0xBEEF, "without it as ever");
        m.write_u64(COUNT as u32, 64).unwrap();
        m.write_u32(GRANULARITY as u32, 0xBEEF).unwrap();
        let (value, error) = call(&ctx, &mut m, "GetWriteWatch", &[0, at, 0x4000, ADDRESSES, COUNT, GRANULARITY]);
        let said = format!("watch not watched: {value:X} error {error} count {} granularity {:X} pages", m.read_u32(COUNT as u32).unwrap(), m.read_u32(GRANULARITY as u32).unwrap());
        assert!(WINDOWS.lines().any(|line| line.trim_end() == said), "{said}");
        // "watch reset not watched: FFFFFFFF error 87", "watch nulls:
        // FFFFFFFF error 998"
        assert_eq!(call(&ctx, &mut m, "ResetWriteWatch", &[at, 0x4000]), (0xFFFF_FFFF, 87));
        assert_eq!(call(&ctx, &mut m, "GetWriteWatch", &[0, at, 0x4000, 0, COUNT, GRANULARITY]), (0xFFFF_FFFF, 998));
    }
}
