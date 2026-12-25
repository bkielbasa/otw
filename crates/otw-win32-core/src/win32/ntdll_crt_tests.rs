//! NTDLL's C runtime exports reach MSVCRT's code in both widths, and
//! only the names NTDLL has.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{serves32, serves64, NAMES};
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::{x64, x86, Sparse};
use crate::win32::{ApiContext, GuestMemory};

const NTDLL: &str = "ntdll.dll";
/// The names the 32-bit MSVCRT, and the 64-bit one, has not got.
const LACKING_32: &[&str] = &["_vscprintf", "_vscwprintf", "_vswprintf", "sscanf"];
const LACKING_64: &[&str] = &[];

fn import(name: &str) -> ImportName {
    ImportName::ByName(name.into())
}

/// The call as the process's program makes it: its value's low half.
fn call(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    if m.1 == 8 {
        let wide = Args::new(args.iter().map(|&a| u64::from(a)).collect(), true);
        crate::win32::x64::call(ctx, m, NTDLL, &import(name), &wide, 0).unwrap_or_else(|| panic!("{name} (64-bit)")).value
    } else {
        let outcome = SystemCalls::call(ctx, m, NTDLL, &import(name), &Args::narrow(args), 0).unwrap_or_else(|| panic!("{name} (32-bit)"));
        assert_eq!(outcome.arg_count, 0, "{name}: the caller takes the arguments off");
        outcome.value
    }
}

#[test]
fn the_list_is_sorted_for_its_binary_search() {
    assert!(NAMES.windows(2).all(|pair| pair[0] < pair[1]), "sorted, each once");
}

/// A name with an argument count is one the call answers too: a program
/// that looked it up must not end in a call OTW cannot make.
#[test]
fn every_name_a_64_bit_program_finds_is_one_it_can_call() {
    let unanswered: Vec<&str> = NAMES
        .iter()
        .copied()
        .filter(|name| {
            let (ctx, mut m) = x64();
            crate::win32::x64::arg_count(&ctx, NTDLL, &import(name)).is_some()
                && crate::win32::x64::call(&ctx, &mut m, NTDLL, &import(name), &Args::new(vec![0; 8], true), 0).is_none()
        })
        .collect();
    assert_eq!(unanswered, Vec::<&str>::new());
}

#[test]
fn every_name_has_msvcrts_code_in_both_widths() {
    let (ctx32, _) = x86();
    let (ctx64, _) = x64();
    let lacking32: Vec<&str> = NAMES.iter().copied().filter(|name| SystemCalls::arg_count(&ctx32, NTDLL, &import(name)).is_none()).collect();
    let lacking64: Vec<&str> = NAMES.iter().copied().filter(|name| crate::win32::x64::arg_count(&ctx64, NTDLL, &import(name)).is_none()).collect();
    // (The ones one width's MSVCRT has not got yet.)
    assert_eq!((lacking32.as_slice(), lacking64.as_slice()), (LACKING_32, LACKING_64), "32-bit, 64-bit");
    for &name in NAMES {
        assert!(crate::win32::has_implementation(NTDLL, &import(name)), "{name}: GetProcAddress finds it");
    }
    for name in ["_setjmp", "longjmp"] {
        assert!(crate::win32::x64::arg_count(&ctx64, NTDLL, &import(name)).is_some(), "{name}");
        assert!(!serves32(NTDLL, name), "{name}: the 64-bit NTDLL's alone");
    }
}

#[test]
fn what_ntdll_does_not_export_is_not_found_there() {
    let (ctx32, _) = x86();
    let (ctx64, _) = x64();
    for name in ["fopen", "malloc", "printf", "exit", "_beginthreadex", "setlocale"] {
        assert!(!serves32(NTDLL, name) && !serves64(NTDLL, name), "{name}");
        assert_eq!(SystemCalls::arg_count(&ctx32, NTDLL, &import(name)), None, "{name} (32-bit)");
        assert_eq!(crate::win32::x64::arg_count(&ctx64, NTDLL, &import(name)), None, "{name} (64-bit)");
    }
    // Another DLL's import of the same name is not NTDLL's.
    assert!(!serves32("kernel32.dll", "atoi") && !serves64("user32.dll", "wcslen"));
    assert!(serves32("NTDLL.DLL", "atoi") && serves64("ntdll", "wcslen"));
}

#[test]
fn the_functions_run() {
    for (ctx, mut m) in [x86(), x64()] {
        let _ = m.write_bytes(0x1000, b"  -1234x\0");
        assert_eq!(call(&ctx, &mut m, "atoi", &[0x1000]) as i32, -1234);
        assert_eq!(call(&ctx, &mut m, "strlen", &[0x1000]), 8);
        let wide: Vec<u8> = "0x1F".encode_utf16().chain(Some(0)).flat_map(u16::to_le_bytes).collect();
        let _ = m.write_bytes(0x1100, &wide);
        assert_eq!(call(&ctx, &mut m, "wcslen", &[0x1100]), 4);
        assert_eq!(call(&ctx, &mut m, "wcstoul", &[0x1100, 0, 16]), 0x1F);
        assert_eq!(call(&ctx, &mut m, "toupper", &[u32::from(b'q')]), u32::from(b'Q'));
        assert_ne!(call(&ctx, &mut m, "isdigit", &[u32::from(b'7')]), 0);
        assert_eq!(call(&ctx, &mut m, "isdigit", &[u32::from(b'x')]), 0);
        // _itoa(value, buffer, radix): the buffer back, the digits in it.
        assert_eq!(call(&ctx, &mut m, "_itoa", &[255, 0x1200, 16]), 0x1200);
        assert_eq!(m.read_bytes(0x1200, 3).as_deref(), Some(&b"ff\0"[..]));
        assert_eq!(call(&ctx, &mut m, "_itoa", &[-12i32 as u32, 0x1200, 10]), 0x1200);
        assert_eq!(m.read_bytes(0x1200, 4).as_deref(), Some(&b"-12\0"[..]));
        let _ = m.write_bytes(0x1400, b"aBc1\0");
        assert_eq!(call(&ctx, &mut m, "_strupr", &[0x1400]), 0x1400);
        assert_eq!(m.read_bytes(0x1400, 5).as_deref(), Some(&b"ABC1\0"[..]));
        assert_eq!(call(&ctx, &mut m, "_strlwr", &[0x1400]), 0x1400);
        assert_eq!(m.read_bytes(0x1400, 5).as_deref(), Some(&b"abc1\0"[..]));
        let _ = m.write_bytes(0x1300, b"abc\0");
        let _ = m.write_bytes(0x1310, b"ABD\0");
        assert!((call(&ctx, &mut m, "_stricmp", &[0x1300, 0x1310]) as i32) < 0);
    }
}
