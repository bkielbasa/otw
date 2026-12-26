//! What the tests of #2261's second round and #2338 share: Windows'
//! answers to `scripts/windows-oracle/gui2261b.c`
//! (testdata/gui2261b-windows.txt) and a call as a 32-bit or a 64-bit
//! program makes it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub use crate::win32::nt6::testing::Sparse;
use crate::{kernel::pe::ImportName, win32::ApiContext};

const WINDOWS: &str = include_str!("testdata/gui2261b-windows.txt");

/// What the probe printed after `case: ` (the 64-bit program's line).
pub fn windows(case: &str) -> &'static str {
    let prefix = format!("{case}: ");
    WINDOWS.lines().find_map(|line| line.strip_prefix(prefix.as_str())).unwrap_or_else(|| panic!("{case}"))
}

/// `line` checked to be one the probe printed, whole (for cases that
/// print several lines).
pub fn printed(line: &str) {
    assert!(WINDOWS.lines().any(|kept| kept == line), "not what Windows printed: {line}");
}

/// [`windows`] for a process of `ptr` bytes a pointer: the 32-bit
/// program's line where it printed another.
pub fn windows_for(ptr: u32, case: &str) -> &'static str {
    let prefix = format!("x86 {case}: ");
    let own = if ptr == 4 { WINDOWS.lines().find_map(|line| line.strip_prefix(prefix.as_str())) } else { None };
    own.unwrap_or_else(|| windows(case))
}

/// A 32-bit and a 64-bit process.
pub fn both() -> [(ApiContext, Sparse); 2] {
    [crate::win32::nt6::testing::x86(), crate::win32::nt6::testing::x64()]
}

/// `dll!name` called as the process's program calls it: what it gave
/// (the low half for a 64-bit one).
pub fn api(ctx: &ApiContext, m: &mut Sparse, dll: &str, name: &str, args: &[u32]) -> u32 {
    if m.1 == 8 {
        let wide = crate::kernel::syscall::Args::new(args.iter().map(|&a| u64::from(a)).collect(), true);
        crate::win32::x64::call(ctx, m, dll, &ImportName::ByName(name.into()), &wide, 0).unwrap_or_else(|| panic!("{name} (64-bit)")).value
    } else {
        crate::win32::nt6::testing::call32(ctx, m, dll, name, args) as u32
    }
}

/// The process's last error set to 0 (as the probe does), `call` made,
/// and what the last error is then.
pub fn error_after<R>(ctx: &ApiContext, call: impl FnOnce() -> R) -> (R, u32) {
    ctx.shared.borrow_mut().last_error = 0;
    let result = call();
    (result, ctx.shared.borrow().last_error)
}

/// `dll!name` called through the system call interface (what a
/// program's import reaches), the thread's last error 0 before it as
/// the probe sets it: what it gave and the last error after.
pub fn sys(ctx: &ApiContext, m: &mut Sparse, dll: &str, name: &str, args: &[u64]) -> (u64, u32) {
    use crate::kernel::syscall::{Args, SystemCalls};
    use crate::win32::GuestMemory;
    let import = ImportName::ByName(name.into());
    ctx.shared.borrow_mut().last_error = 0;
    let wide = m.1 == 8;
    let args = if wide {
        let _ = m.write_u32(m.current_tib() + crate::win32::native::TEB_LAST_ERROR, 0);
        Args::new(args.to_vec(), true)
    } else {
        let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
        assert_eq!(SystemCalls::arg_count(ctx, dll, &import), Some(narrow.len()), "{name}'s 32-bit slots");
        Args::narrow(&narrow)
    };
    let outcome = SystemCalls::call(ctx, m, dll, &import, &args, 0).unwrap_or_else(|| panic!("{name} not handled"));
    let value = if wide { outcome.wide.unwrap_or(u64::from(outcome.value)) } else { u64::from(outcome.value) };
    (value, ctx.shared.borrow().last_error)
}

/// A number as C's `%#x` prints it: 0 without the prefix.
pub fn c_hex(value: u32) -> String {
    if value == 0 { "0".into() } else { format!("{value:#x}") }
}
