//! What an ARM64 program's `setjmp` stores (#2733), under each name of each
//! runtime DLL, against Windows on ARM's `store` line
//! (testdata/jump2733-windows-arm64.txt). The whole round is
//! `jump_arm64_cpu_tests`; the `__finally` blocks between are
//! `seh64::long_jump_tests`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::fp2426_tests::Thread;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::{ApiContext, GuestMemoryAt, ImportName};

pub(super) const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/jump2733-windows-arm64.txt");

/// The kept lines of `section` that say `what`, after it.
pub(super) fn measured(section: &str, what: &str) -> Vec<&'static str> {
    WINDOWS
        .lines()
        .filter(|line| line.starts_with(&format!("{section} ")))
        .filter_map(|line| line.splitn(4, ' ').nth(3)?.strip_prefix(what)?.strip_prefix(": "))
        .collect()
}

/// The DLLs and their name for setjmp on Windows on ARM.
pub(super) fn exported() -> Vec<(&'static str, &'static str)> {
    let found: Vec<_> = WINDOWS
        .lines()
        .filter_map(|line| line.strip_prefix("exports ")?.split_once(" - exports: "))
        .map(|(dll, names)| (dll, names.strip_suffix(" longjmp").expect("longjmp beside it")))
        .collect();
    assert_eq!(found.len(), 4);
    found
}

const BUFFER: u64 = 0x7000;
const FRAME: u64 = 0x9100;

#[test]
fn setjmp_stores_windows_on_arm_s_buffer() {
    let line = measured("regs", "store")[0];
    // (VCRUNTIME140 is the program's own DLL, not OTW's.)
    for (dll, name) in exported().into_iter().filter(|(dll, _)| *dll != "vcruntime140.dll") {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        ctx.shared.borrow_mut().arm64 = true;
        let mut thread = Thread::new(0x0040_0000, 0x10);
        for (index, x) in thread.registers.arm64_x.iter_mut().enumerate() {
            *x = 0xA000_0000_0000_0000 + index as u64;
        }
        for (index, v) in thread.registers.v.iter_mut().enumerate() {
            *v = (0xC000_0000_0000_0000_B000_0000_0000_0000_u128 + index as u128).to_le_bytes();
        }
        thread.registers.arm64_sp = 0x9000;
        for offset in (0..0x100).step_by(8) {
            thread.write_u64_at(BUFFER + offset, 0xCCCC_CCCC_CCCC_CCCC).unwrap();
        }
        let outcome = SystemCalls::call(&ctx, &mut thread, dll, &ImportName::ByName(name.into()), &Args::from_wide(&[BUFFER, FRAME], true), 0);
        assert_eq!(outcome.unwrap_or_else(|| panic!("{dll} has no {name}")).wide, Some(0));
        for (index, field) in line.split(' ').enumerate() {
            let (offset, what) = field.split_once('=').unwrap();
            assert_eq!(u64::from_str_radix(offset, 16).unwrap(), index as u64 * 8);
            let number = |text: &str| text.parse::<u64>().unwrap();
            let expected = match what {
                "entry" => FRAME,
                "sp" => 0x9000,
                "return" => 0xA000_0000_0000_0000 + 30,
                "untouched" => 0xCCCC_CCCC_CCCC_CCCC,
                _ if what.starts_with("0x") => u64::from_str_radix(&what[2..], 16).unwrap(),
                _ if what.starts_with('x') => 0xA000_0000_0000_0000 + number(&what[1..]),
                _ => 0xB000_0000_0000_0000 + number(what.strip_prefix('d').unwrap()),
            };
            assert_eq!(thread.read_u64_at(BUFFER + index as u64 * 8), Some(expected), "{dll} {field}");
        }
        assert_eq!(thread.set, 0, "setjmp changes no register");
    }
}
