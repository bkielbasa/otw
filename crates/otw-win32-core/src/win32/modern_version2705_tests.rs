//! Which bytes of the caller's structure RtlGetVersion and GetVersionEx
//! write, as `verinfo2705.c` prints them, against what Windows printed
//! (`testdata/verinfo2705-windows.txt`, #2705: Avalonia's structure has 148
//! bytes, and what is on the stack after it is another function's).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::Sparse, ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("testdata/verinfo2705-windows.txt");
const INFO: u32 = 0x4000;

/// The probe's line of `function` for a structure that says it has `size`.
fn line(ctx: &ApiContext, wide: bool, function: &str, size: u32) -> String {
    let mut changed = [false; 513];
    let (mut result, mut error, mut after) = (0, 0, 0);
    for fill in [0xCC, 0x33] {
        let mut m = Sparse::new(if wide { 8 } else { 4 });
        m.write_bytes(INFO, &[fill; 512]).unwrap();
        m.write_u32(INFO, size).unwrap();
        ctx.shared.borrow_mut().last_error = 0xDEAD;
        if wide {
            // (A 64-bit thread's is its TEB's LastErrorValue.)
            let teb = m.current_tib();
            m.write_u32(teb + 0x68, 0xDEAD).unwrap();
        }
        let dll = if function.starts_with("Rtl") { "ntdll.dll" } else { "KERNEL32.dll" };
        let args = if wide { Args::new(vec![u64::from(INFO)], true) } else { Args::narrow(&[INFO]) };
        let outcome = SystemCalls::call(ctx, &mut m, dll, &ImportName::ByName(function.into()), &args, 0).unwrap();
        (result, error, after) = (outcome.value, ctx.shared.borrow().last_error, m.read_u32(INFO).unwrap());
        for (at, &byte) in m.read_bytes(INFO, 512).unwrap().iter().enumerate().skip(4) {
            changed[at] |= byte != fill;
        }
    }
    let mut line = format!("{function} size={size} ret=0x{result:x} gle={error} size-after={after} wrote");
    let mut at = 4;
    while at < 512 {
        let end = (at..=512).find(|&i| !changed[i]).unwrap();
        if end > at {
            line += &format!(" {at}-{end}");
        }
        at = end + 1;
    }
    line
}

#[test]
fn a_version_structure_is_written_where_windows_writes_it_and_no_further() {
    for wide in [false, true] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = wide;
        for windows in WINDOWS.lines() {
            let mut words = windows.split(' ');
            let function = words.next().unwrap();
            let size = words.next().unwrap().strip_prefix("size=").unwrap().parse().unwrap();
            assert_eq!(line(&ctx, wide, function, size), windows, "wide {wide}");
        }
    }
}
