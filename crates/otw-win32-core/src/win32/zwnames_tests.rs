//! NTDLL's `Zw` names are its `Nt` functions (#2255), for 32- and 64-bit
//! programs.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::{x64, x86, Sparse};
use crate::win32::{ApiContext, GuestMemory};

/// The names Windows' 64-bit NTDLL exports.
const EXPORTS: &str = include_str!("../../../../scripts/api-inventory/exports/x64/ntdll.dll.txt");

fn import(name: &str) -> ImportName {
    ImportName::ByName(name.into())
}

fn count(ctx: &ApiContext, wide: bool, name: &str) -> Option<usize> {
    if wide { ctx.arg_count64("ntdll.dll", &import(name)) } else { SystemCalls::arg_count(ctx, "ntdll.dll", &import(name)) }
}

fn call(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u64]) -> u32 {
    let args = Args::from_wide(args, m.1 == 8);
    SystemCalls::call(ctx, m, "ntdll.dll", &import(name), &args, 0).unwrap_or_else(|| panic!("{name}")).value
}

#[test]
fn the_list_is_in_order() {
    assert!(ZW.windows(2).all(|two| two[0] < two[1]));
}

/// Every `Zw` name Windows exports counts what its `Nt` name does; one
/// whose `Nt` function OTW has is missing from the list otherwise.
#[test]
fn each_zw_name_counts_as_its_nt_function() {
    for (wide, ctx) in [(true, x64().0), (false, x86().0)] {
        let mut served = 0;
        for zw in EXPORTS.lines().filter_map(|line| line.split_whitespace().nth(1)).filter(|name| name.starts_with("Zw")) {
            let nt = format!("Nt{}", &zw[2..]);
            let counted = count(&ctx, wide, zw);
            assert_eq!(counted, count(&ctx, wide, &nt), "{zw}, 64-bit: {wide}");
            served += usize::from(counted.is_some());
        }
        assert!(served > 100, "{served} served");
        assert_eq!(count(&ctx, wide, "ZwNoSuchService"), None);
    }
}

#[test]
fn a_zw_call_is_the_nt_call() {
    for (ctx, mut m) in [x64(), x86()] {
        let out = 0x9000u32;
        // (&event, access, attributes, type, state).
        assert_eq!(call(&ctx, &mut m, "ZwCreateEvent", &[u64::from(out), 0x1F_0003, 0, 0, 0]), 0);
        let event = u64::from(m.read_u32(out).unwrap());
        assert_eq!(call(&ctx, &mut m, "ZwSetEvent", &[event, u64::from(out) + 16]), 0);
        // (event, class 0, &{type, state}, 8, &length).
        assert_eq!(call(&ctx, &mut m, "ZwQueryEvent", &[event, 0, u64::from(out) + 32, 8, 0]), 0);
        assert_eq!(m.read_u32(out + 36), Some(1), "set");
        assert_eq!(call(&ctx, &mut m, "ZwClose", &[event]), 0);
        assert_ne!(call(&ctx, &mut m, "NtSetEvent", &[event, 0]), 0, "closed by the other name");
    }
}

/// GetProcAddress of either name gives one address, as on Windows.
#[test]
fn both_names_have_one_thunk() {
    for (mut ctx, _) in [x64(), x86()] {
        std::rc::Rc::make_mut(&mut ctx.builtin).insert("__dynamic_base".into(), 0x7000_0000);
        let thunk = |name: &str| crate::win32::kernel32::dynamic_thunk(&ctx, "ntdll.dll", name);
        assert!(thunk("ZwDelayExecution").is_some());
        assert_eq!(thunk("ZwDelayExecution"), thunk("NtDelayExecution"));
    }
}
