//! OLEAUT32's functions by their numbers (#2695): programs import them so
//! as often as by name (Ditto SystemTimeToVariantTime as #184), and OTW's
//! are spread over tables of three crates (`oleaut::ordinals`, `picture`,
//! `ole`). Every export of Windows' oleaut32.dll
//! (`scripts/api-inventory/exports`) that OTW has by its name is one it
//! has by its number, the same function, for a 32-bit and a 64-bit
//! program. This crate has the test because only here every DLL family is
//! registered.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::kernel::syscall::SystemCalls;
use crate::win32::ApiContext;

const X64: &str = include_str!("../../scripts/api-inventory/exports/x64/oleaut32.dll.txt");
const X86: &str = include_str!("../../scripts/api-inventory/exports/x86/oleaut32.dll.txt");

/// How many arguments OTW takes for OLEAUT32's `import` (None: not there).
fn arguments(ctx: &ApiContext, import: &ImportName, x64: bool) -> Option<usize> {
    if x64 { ctx.arg_count64("OLEAUT32.dll", import) } else { ctx.arg_count("OLEAUT32.dll", import) }
}

#[test]
fn every_function_there_by_name_is_there_by_its_number() {
    for (exports, x64) in [(X86, false), (X64, true)] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        let mut there = 0;
        let mut wrong = Vec::new();
        for line in exports.lines() {
            let mut words = line.split_whitespace();
            let (Some(Ok(ordinal)), Some(name)) = (words.next().map(str::parse::<u16>), words.next()) else { continue };
            let by_name = arguments(&ctx, &ImportName::ByName(name.into()), x64);
            // (The entry points every COM DLL has are asked for by name
            // alone; their numbers differ between the two DLLs.)
            let entry_point = ["DllCanUnloadNow", "DllGetClassObject", "DllRegisterServer", "DllUnregisterServer"].contains(&name);
            if by_name.is_none() || entry_point {
                continue;
            }
            there += 1;
            let by_number = arguments(&ctx, &ImportName::Ordinal(ordinal), x64);
            if by_number != by_name {
                wrong.push(format!("#{ordinal} {name}: {by_number:?} arguments, by name {by_name:?}"));
            }
        }
        assert!(there > 300, "{there} functions by name");
        assert!(wrong.is_empty(), "x64 {x64}:\n{}", wrong.join("\n"));
    }
}
