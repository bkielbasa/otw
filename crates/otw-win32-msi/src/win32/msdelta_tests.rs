//! MSDELTA.DLL's functions refuse, in both widths.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::ERROR_CALL_NOT_IMPLEMENTED;
use crate::kernel::{pe::ImportName, syscall::Args};
use crate::win32::nt6::testing::{call32, x64, x86};

#[test]
fn a_program_that_imports_msdelta_starts() {
    assert!(crate::win32::dlls::builtin_dll("msdelta.dll"));
}

#[test]
fn a_32_bit_program_gives_the_buffers_by_value() {
    let (ctx, mut m) = x86();
    for (name, count) in [("GetDeltaInfoB", 4), ("ApplyDeltaProvidedB", 10)] {
        let import = ImportName::ByName(name.into());
        // (The callee takes them off the stack: a wrong count ends the program.)
        assert_eq!(crate::win32::arg_count("msdelta.dll", &import), Some(count), "{name}");
        ctx.shared.borrow_mut().last_error = 0;
        assert_eq!(call32(&ctx, &mut m, "msdelta.dll", name, &vec![0; count]), 0, "{name}");
        assert_eq!(ctx.shared.borrow().last_error, ERROR_CALL_NOT_IMPLEMENTED, "{name}");
    }
}

#[test]
fn a_64_bit_program_gives_the_buffers_by_address() {
    let (ctx, mut m) = x64();
    for (name, count) in [("GetDeltaInfoB", 2), ("ApplyDeltaProvidedB", 5)] {
        let import = ImportName::ByName(name.into());
        assert_eq!(crate::win32::x64::arg_count(&ctx, "msdelta.dll", &import), Some(count), "{name}");
        ctx.shared.borrow_mut().last_error = 0;
        let args = vec![0; count];
        let done = crate::win32::x64::call(&ctx, &mut m, "msdelta.dll", &import, &Args::from_wide(&args, true), 0).expect("served");
        assert_eq!(done.wide.unwrap_or(done.value.into()), 0, "{name}");
        assert_eq!(ctx.shared.borrow().last_error, ERROR_CALL_NOT_IMPLEMENTED, "{name}");
    }
}
