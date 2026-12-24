//! KERNEL32's small functions as a 32-bit and a 64-bit program call
//! them, against Windows' answers to `api1941.c`
//! (testdata/api1941-windows.txt) where it asked, and the functions they
//! are made of where they are another's other form.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{api, both, field, get, lines, put, Sparse};
use crate::win32::{ApiContext, GuestMemory};

const K32: &str = "KERNEL32.dll";
const OUT: u32 = 0x1800;
/// Above 64 KiB: a pointer below it is an atom's number.
const TEXT: u32 = 0x1_1000;
const BUF: u32 = 0x2000;
const BUF2: u32 = 0x2800;
const PROCESS: u32 = u32::MAX;

fn error(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow().last_error
}

#[test]
fn app_policies_are_a_desktop_programs_and_want_a_token() {
    let mut checked = 0;
    for (ctx, mut m) in both() {
        for line in lines("AppPolicyGet").into_iter().filter(|l| l.contains(" token=")) {
            let name = line.split(' ').next().unwrap();
            let token = if line.contains("token=-6") { 0xFFFF_FFFA } else { PROCESS };
            let _ = m.write_u32(OUT, 77);
            let ret = api(&ctx, &mut m, K32, name, &[token, OUT]) as i32;
            assert_eq!(ret.to_string(), field(line, "ret"), "{line}");
            assert_eq!(m.read_u32(OUT).unwrap().to_string(), field(line, "value"), "{line}");
            checked += 1;
        }
    }
    assert_eq!(checked, 2 * 16);
}

#[test]
fn convert_default_locale_completes_a_language_alone() {
    let calls = lines("ConvertDefaultLocale ");
    assert_eq!(calls.len(), 10);
    for (ctx, mut m) in both() {
        for line in &calls {
            let words: Vec<&str> = line.split(' ').collect();
            let lcid = u32::from_str_radix(words[1], 16).unwrap();
            let user = api(&ctx, &mut m, K32, "GetUserDefaultLCID", &[]);
            let windows = u32::from_str_radix(words[3], 16).unwrap();
            // The runner's user and system locale are en-US (409).
            let expected = if matches!(lcid, 0 | 0x400 | 0x800) { user } else { windows };
            assert_eq!(api(&ctx, &mut m, K32, "ConvertDefaultLocale", &[lcid]), expected, "{line}");
        }
    }
}

#[test]
fn numa_and_processor_groups_are_one_node_and_one_group() {
    for (ctx, mut m) in both() {
        assert_eq!(api(&ctx, &mut m, K32, "GetMaximumProcessorGroupCount", &[]), 1);
        for (name, node, ret, err, wrote) in [
            ("GetNumaProximityNode", 0, 1, 0xDEAD, true),
            ("GetNumaProximityNode", 5, 0, 1168, false),
            ("GetNumaProximityNodeEx", 0, 1, 0xDEAD, true),
            ("GetNumaAvailableMemoryNode", 0, 1, 0xDEAD, true),
            ("GetNumaAvailableMemoryNode", 5, 0, 87, false),
            ("GetNumaAvailableMemoryNodeEx", 0, 1, 0xDEAD, true),
            ("GetNumaNodeProcessorMaskEx", 0, 1, 0xDEAD, true),
            ("GetNumaNodeProcessorMaskEx", 5, 0, 87, false),
        ] {
            let _ = m.write_bytes(OUT, &[0x77; 16]);
            ctx.shared.borrow_mut().last_error = 0xDEAD;
            assert_eq!(api(&ctx, &mut m, K32, name, &[node, OUT]), ret, "{name} {node}");
            assert_eq!(error(&ctx), err, "{name} {node}");
            let first = m.read_u32(OUT).unwrap();
            assert_eq!(first != 0x7777_7777, wrote, "{name} {node}");
        }
        // The mask is the processors', group 0, its reserved words 0.
        let _ = m.write_bytes(OUT, &[0x77; 16]);
        api(&ctx, &mut m, K32, "GetNumaNodeProcessorMaskEx", &[0, OUT]);
        let width = m.ptr_size();
        assert_ne!(m.read_ptr(OUT).unwrap(), 0);
        assert_eq!(m.read_bytes(OUT + width, 8).unwrap(), [0; 8]);
        // The node: 0 in a byte, or in a word for the Ex form.
        let _ = m.write_bytes(OUT, &[0x77; 4]);
        api(&ctx, &mut m, K32, "GetNumaProximityNode", &[0, OUT]);
        assert_eq!(m.read_bytes(OUT, 2).unwrap(), [0, 0x77]);
        for line in ["GetNumaProximityNode 0 -> ret=1 err=57005 node=0", "GetNumaProximityNode 5 -> ret=0 err=1168 node=77", "GetNumaNodeProcessorMaskEx 0 -> ret=1 err=57005 group=0"] {
            assert_eq!(lines(line).len(), 1, "{line}");
        }
    }
}

#[test]
fn the_machines_queries_answer_as_windows_does() {
    for (ctx, mut m) in both() {
        ctx.shared.borrow_mut().last_error = 0xDEAD;
        assert_eq!(api(&ctx, &mut m, K32, "GetPhysicallyInstalledSystemMemory", &[OUT]), 1);
        assert_eq!(error(&ctx), 0);
        assert_ne!(m.read_u64(OUT).unwrap(), 0);
        assert_eq!(api(&ctx, &mut m, K32, "GetPhysicallyInstalledSystemMemory", &[0]), 0);
        assert_eq!(error(&ctx), 87);
        let _ = m.write_u32(OUT, 77);
        assert_eq!(api(&ctx, &mut m, K32, "GetFirmwareType", &[OUT]), 1);
        assert_eq!(m.read_u32(OUT), Some(2), "UEFI");
        let _ = m.write_u32(OUT, 77);
        assert_eq!(api(&ctx, &mut m, K32, "IsProcessCritical", &[PROCESS, OUT]), 1);
        assert_eq!(m.read_u32(OUT), Some(0));
        assert_ne!(api(&ctx, &mut m, K32, "WTSGetActiveConsoleSessionId", &[]), 0);
        for (name, ret) in [("GetPackageFamilyName", 15700), ("GetPackageFullName", 15700), ("GetApplicationUserModelId", 15703)] {
            let _ = m.write_u32(OUT, 0);
            assert_eq!(api(&ctx, &mut m, K32, name, &[PROCESS, OUT, 0]), ret, "{name}");
            assert_eq!(lines(&format!("{name} -> ret={ret}")).len(), 1, "{name}");
        }
        assert_eq!(api(&ctx, &mut m, K32, "EncodeSystemPointer", &[0x1234_5678]), 0x1234_5678);
        assert_eq!(api(&ctx, &mut m, K32, "DecodeSystemPointer", &[0x1234_5678]), 0x1234_5678);
        api(&ctx, &mut m, K32, "RestoreLastError", &[1234]);
        assert_eq!(error(&ctx), 1234);
    }
    assert_eq!(lines("GetFirmwareType -> ret=1 err=57005 type=2").len(), 1);
    assert_eq!(lines("IsProcessCritical -> ret=1 err=57005 crit=0").len(), 1);
}

/// Both functions' answers and what each wrote to its buffer.
fn same(ctx: &ApiContext, m: &mut Sparse, one: (&str, &[u32]), other: (&str, &[u32]), wide: bool) {
    let a = api(ctx, m, K32, one.0, one.1);
    let a_text = get(m, BUF, wide);
    let b = api(ctx, m, K32, other.0, other.1);
    assert_eq!((a, a_text), (b, get(m, BUF2, wide)), "{} and {}", one.0, other.0);
}

#[test]
fn other_forms_are_the_functions_they_stand_for() {
    for (ctx, mut m) in both() {
        same(&ctx, &mut m, ("GetTempPath2A", &[260, BUF]), ("GetTempPathA", &[260, BUF2]), false);
        same(&ctx, &mut m, ("GetSystemDefaultLocaleName", &[BUF, 85]), ("GetUserDefaultLocaleName", &[BUF2, 85]), true);
        // The unsuffixed exports.
        put(&mut m, BUF, "abc", false);
        put(&mut m, TEXT, "Def", false);
        assert_eq!(api(&ctx, &mut m, K32, "lstrlen", &[BUF]), 3);
        assert_eq!(api(&ctx, &mut m, K32, "lstrcat", &[BUF, TEXT]), BUF);
        assert_eq!(get(&mut m, BUF, false), "abcDef");
        assert_eq!(api(&ctx, &mut m, K32, "lstrcpyn", &[BUF2, BUF, 3]), BUF2);
        assert_eq!(get(&mut m, BUF2, false), "ab");
        assert_eq!(api(&ctx, &mut m, K32, "lstrcpy", &[BUF2, TEXT]), BUF2);
        put(&mut m, BUF, "dEF", false);
        assert_ne!(api(&ctx, &mut m, K32, "lstrcmp", &[BUF, BUF2]), 0);
        assert_eq!(api(&ctx, &mut m, K32, "lstrcmpi", &[BUF, BUF2]), 0);
        // The atoms' W forms.
        put(&mut m, TEXT, "Atom1941", true);
        let atom = api(&ctx, &mut m, K32, "AddAtomW", &[TEXT]);
        assert_ne!(atom, 0);
        assert_eq!(api(&ctx, &mut m, K32, "FindAtomW", &[TEXT]), atom);
        assert_eq!(api(&ctx, &mut m, K32, "GetAtomNameW", &[atom, BUF, 64]), 8);
        assert_eq!(get(&mut m, BUF, true), "Atom1941");
        // A number as its atom.
        assert_eq!(api(&ctx, &mut m, K32, "AddAtomW", &[42]), 42);
        // A file that is not there: what the W functions say of it.
        put(&mut m, TEXT, "C:\\no\\such\\file1941", false);
        put(&mut m, BUF, "C:\\no\\such\\file1941", true);
        let a = api(&ctx, &mut m, K32, "GetFileAttributesExA", &[TEXT, 0, OUT]);
        let a_error = error(&ctx);
        assert_eq!((a, a_error), (api(&ctx, &mut m, K32, "GetFileAttributesExW", &[BUF, 0, OUT]), error(&ctx)));
        // A NULL locale name is the user's.
        put(&mut m, TEXT, "1234.5", true);
        same(&ctx, &mut m, ("GetNumberFormatEx", &[0, 0, TEXT, 0, BUF, 64]), ("GetNumberFormatW", &[0x400, 0, TEXT, 0, BUF2, 64]), true);
    }
}
