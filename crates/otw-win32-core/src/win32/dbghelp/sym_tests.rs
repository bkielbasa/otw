//! The symbol handler against Windows' answers (`dbg1613.c`, run
//! 51344621535): a probe with no PDB, whose symbols are its exports.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::dbghelp::test_support::{call, image, measured, process, text, Memory, EXPORTS, IMAGE_SIZE, KERNEL32, ME, PROGRAM, PROGRAM_PATH, TIME_STAMP, X64, X86};

const ALPHA: u64 = PROGRAM + 0x1010;
const BETA: u64 = PROGRAM + 0x101C;
const DATA: u64 = PROGRAM + 0x4000;
const INFO: u64 = 0x9000;
const DISP: u64 = 0x8F00;
const OUT: u64 = 0xA000;

/// A SYMBOL_INFO with room for `max` characters, its other bytes 0xCC.
fn symbol_info(memory: &mut Memory, max: u32) {
    memory.put(INFO, &[0xCC; 200]);
    memory.put32(INFO, 88);
    memory.put32(INFO + 80, max);
}

fn name_at(memory: &Memory, va: u64, len: usize) -> Vec<u8> {
    (0..len as u64).map(|i| memory.bytes.get(&(va + i)).copied().unwrap_or(0)).collect()
}

#[test]
fn the_calls_before_sym_initialize_fail_with_an_invalid_handle() {
    let (ctx, mut memory) = process(true);
    symbol_info(&mut memory, 64);
    memory.put64(DISP, 0xAAAA);
    assert_eq!(call(&ctx, &mut memory, "SymFromAddr", &[ME, ALPHA, DISP, INFO]), (0, 6));
    assert_eq!(memory.u64_at(DISP), 0xAAAA, "untouched");
    assert_eq!(call(&ctx, &mut memory, "SymGetModuleBase64", &[ME, ALPHA]), (0, 6));
    assert_eq!(call(&ctx, &mut memory, "SymCleanup", &[ME]), (0, 6));
    assert_eq!(call(&ctx, &mut memory, "SymFunctionTableAccess64", &[ME, ALPHA]), (0, 6));
    assert_eq!(call(&ctx, &mut memory, "SymGetOptions", &[]).0, 2);
    for line in [
        "SymFromAddr before init: SymFromAddr alpha max=64 -> 0 err=6 disp=untouched",
        "SymGetModuleBase64 before init -> 0 err=6",
        "SymCleanup before init -> 0 err=6",
        "SymFunctionTableAccess64 before init -> 0 err=6",
        "SymGetOptions before -> 0x2",
    ] {
        assert!(measured(X64, line) && measured(X86, line), "{line}");
    }
}

#[test]
fn a_session_not_invading_has_no_modules_until_refreshed_or_loaded() {
    let (ctx, mut memory) = process(true);
    assert_eq!(call(&ctx, &mut memory, "SymInitialize", &[ME, 0, 0]), (1, 203));
    assert_eq!(call(&ctx, &mut memory, "SymInitialize", &[ME, 0, 0]), (1, 6), "again: counted");
    assert_eq!(call(&ctx, &mut memory, "SymGetModuleBase64", &[ME, ALPHA]), (0, 0));
    symbol_info(&mut memory, 64);
    memory.put64(DISP, 0xAAAA);
    assert_eq!(call(&ctx, &mut memory, "SymFromAddr", &[ME, ALPHA, DISP, INFO]), (0, 126));
    assert_eq!(memory.u64_at(DISP), 0xAAAA);
    memory.put32(OUT, 0x690);
    assert_eq!(call(&ctx, &mut memory, "SymGetModuleInfo64", &[ME, ALPHA, OUT]), (0, 126));
    // Refreshed: the process's modules, how many.
    assert_eq!(call(&ctx, &mut memory, "SymRefreshModuleList", &[ME]), (2, 0));
    assert_eq!(call(&ctx, &mut memory, "SymGetModuleBase64", &[ME, ALPHA]).0, PROGRAM);
    assert_eq!(call(&ctx, &mut memory, "SymUnloadModule64", &[ME, PROGRAM]), (1, 0));
    assert_eq!(call(&ctx, &mut memory, "SymUnloadModule64", &[ME, PROGRAM]), (0, 87));
    assert_eq!(call(&ctx, &mut memory, "SymGetModuleBase64", &[ME, ALPHA]).0, 0);
    let path = text(&mut memory, 0xB000, PROGRAM_PATH);
    let load = [ME, 0, path, 0, PROGRAM, u64::from(IMAGE_SIZE), 0, 0];
    assert_eq!(call(&ctx, &mut memory, "SymLoadModuleEx", &load), (PROGRAM, 0));
    assert_eq!(call(&ctx, &mut memory, "SymLoadModuleEx", &load), (0, 0), "loaded already");
    let missing = text(&mut memory, 0xB400, "C:\\nowhere\\none.dll");
    assert_eq!(call(&ctx, &mut memory, "SymLoadModuleEx", &[ME, 0, missing, 0, 0x1000_0000, 0x1000, 0, 0]), (0, 18));
    let by_name = text(&mut memory, 0xB600, "kernel32.dll");
    assert_eq!(call(&ctx, &mut memory, "SymLoadModuleEx", &[ME, 0, by_name, 0, 0, 0, 0, 0]), (0, 18));
    // Two SymCleanups for two SymInitializes, then none open.
    assert_eq!(call(&ctx, &mut memory, "SymCleanup", &[ME]), (1, 0));
    assert_eq!(call(&ctx, &mut memory, "SymCleanup", &[ME]), (1, 0));
    assert_eq!(call(&ctx, &mut memory, "SymCleanup", &[ME]), (0, 6));
    assert_eq!(call(&ctx, &mut memory, "SymGetModuleBase64", &[0x1234, ALPHA]), (0, 6), "a handle never initialized");
    for line in [
        "SymInitialize(NULL, FALSE) -> 1 err=203 options=0x2",
        "SymInitialize again -> 1 err=6",
        "SymGetModuleBase64 not invaded -> 0 err=0",
        "SymFromAddr alpha not invaded max=64 -> 0 err=126 disp=untouched",
        "SymGetModuleInfo64 not invaded -> 0 err=126",
        "SymGetModuleBase64 after refresh -> self",
        "SymUnloadModule64 self -> 1 err=0",
        "SymUnloadModule64 self again -> 0 err=87",
        "SymLoadModuleEx self -> self err=0",
        "SymLoadModuleEx self again -> 0 err=0",
        "SymLoadModuleEx missing file -> 0 err=18",
        "SymLoadModuleEx kernel32 by name, base 0 -> 0 err=18",
        "SymCleanup -> 1 err=0",
        "SymCleanup again -> 1 err=0",
        "SymGetModuleBase64 other handle -> 0 err=6",
    ] {
        assert!(measured(X64, line) && measured(X86, line), "{line}");
    }
    assert!(measured(X64, "SymRefreshModuleList -> 12 err=0"), "the count of the process's modules");
}

#[test]
fn a_module_loaded_at_once_says_its_exports_a_deferred_one_nothing_yet() {
    let (ctx, mut memory) = process(true);
    call(&ctx, &mut memory, "SymInitialize", &[ME, 0, 0]);
    let path = text(&mut memory, 0xB000, PROGRAM_PATH);
    // Loaded with SYMOPT_DEFERRED_LOADS off, its size from the image.
    assert_eq!(call(&ctx, &mut memory, "SymLoadModuleExW", &[ME, 0, 0, 0, PROGRAM, 0, 0, 0]).0, PROGRAM);
    let _ = path;
    memory.put(OUT, &[0xCC; 0x690]);
    memory.put32(OUT, 0x690);
    assert_eq!(call(&ctx, &mut memory, "SymGetModuleInfo64", &[ME, ALPHA, OUT]), (1, 0));
    assert_eq!(memory.u64_at(OUT + 8), PROGRAM);
    assert_eq!(memory.u32_at(OUT + 16), IMAGE_SIZE);
    assert_eq!(memory.u32_at(OUT + 20), TIME_STAMP, "timestamp=set");
    assert_eq!(memory.u32_at(OUT + 24), 0, "checksum=0");
    assert_eq!(memory.u32_at(OUT + 28), EXPORTS.len() as u32, "numsyms=6");
    assert_eq!(memory.u32_at(OUT + 32), 4, "SymExport");
    assert_eq!(name_at(&memory, OUT + 36, 12), b"dbg1613-x64\0");
    assert_eq!(name_at(&memory, OUT + 68, PROGRAM_PATH.len() + 1), [PROGRAM_PATH.as_bytes(), &[0]].concat());
    assert_eq!(name_at(&memory, OUT + 324, PROGRAM_PATH.len() + 1), [PROGRAM_PATH.as_bytes(), &[0]].concat(), "loaded");
    assert_eq!(memory.u32_at(OUT + 836), 0, "no CodeView");
    assert_eq!(memory.u32_at(OUT + 1672), 0x8664, "machine");
    assert!(measured(
        X64,
        "SymGetModuleInfo64 renamed -> 1 err=0 base=self size=image timestamp=set checksum=0 numsyms=6 symtype=4 module=\"dbg1613-x64\" image=\"dbg1613-x64.exe\" image_full=1 loaded=\"dbg1613-x64.exe\" pdb=\"\" cvsig=0x0 cvdata=\"\" pdbsig=0 pdbage=0 pdbunmatched=0 dbgunmatched=0 lines=0 globals=0 types=0 sourceindexed=0 publics=0 machine=0x8664 reserved=0"
    ));
    // The three versions' sizes; no other.
    for (size, answer) in [(0x248, (1, 0)), (0x548, (1, 0)), (0x200, (0, 87)), (0, (0, 87))] {
        memory.put32(OUT, size);
        assert_eq!(call(&ctx, &mut memory, "SymGetModuleInfo64", &[ME, ALPHA, OUT]), answer, "{size:#x}");
    }
    assert!(measured(X64, "SymGetModuleInfo64 renamed size=0x200 -> 0 err=87 symtype=0"));
    // The wide one.
    memory.put32(OUT, 0xCC0);
    assert_eq!(call(&ctx, &mut memory, "SymGetModuleInfoW64", &[ME, ALPHA, OUT]), (1, 0));
    assert_eq!(name_at(&memory, OUT + 36, 6), [b'd', 0, b'b', 0, b'g', 0]);
    assert_eq!(memory.u32_at(OUT + 3252), 0x8664);

    // Invading with SYMOPT_DEFERRED_LOADS: deferred, no stamp, no
    // symbols, no loaded image, no machine, until a symbol is asked.
    let (ctx, mut memory) = process(true);
    call(&ctx, &mut memory, "SymSetOptions", &[6]);
    assert_eq!(call(&ctx, &mut memory, "SymInitializeW", &[ME, 0, 1]), (1, 0));
    assert_eq!(call(&ctx, &mut memory, "SymGetOptions", &[]).0, 6);
    memory.put(OUT, &[0xCC; 0x690]);
    memory.put32(OUT, 0x690);
    assert_eq!(call(&ctx, &mut memory, "SymGetModuleInfo64", &[ME, KERNEL32 + 0x10, OUT]), (1, 0));
    assert_eq!((memory.u32_at(OUT + 20), memory.u32_at(OUT + 28), memory.u32_at(OUT + 32)), (0, 0, 5));
    assert_eq!(name_at(&memory, OUT + 36, 9), b"KERNEL32\0");
    assert_eq!(memory.bytes[&(OUT + 324)], 0, "no loaded image");
    assert_eq!(memory.u32_at(OUT + 1672), 0);
    assert!(measured(
        X64,
        "SymGetModuleInfo64 kernel32 -> 1 err=0 base=other size=other timestamp=0 checksum=0 numsyms=0 symtype=5 module=\"KERNEL32\" image=\"KERNEL32.DLL\" image_full=1 loaded=\"\" pdb=\"\" cvsig=0x0 cvdata=\"\" pdbsig=0 pdbage=0 pdbunmatched=0 dbgunmatched=0 lines=0 globals=0 types=0 sourceindexed=0 publics=0 machine=0x0 reserved=0"
    ));
    assert!(measured(X64, "SymInitializeW(NULL, TRUE) -> 1 err=0 options=0x6"));
    // The ends of a module.
    assert_eq!(call(&ctx, &mut memory, "SymGetModuleBase64", &[ME, PROGRAM]).0, PROGRAM);
    assert_eq!(call(&ctx, &mut memory, "SymGetModuleBase64", &[ME, PROGRAM + u64::from(IMAGE_SIZE) - 1]).0, PROGRAM);
    assert_eq!(call(&ctx, &mut memory, "SymGetModuleBase64", &[ME, PROGRAM + u64::from(IMAGE_SIZE)]), (0, 0));
    assert_eq!(call(&ctx, &mut memory, "SymGetModuleInfo64", &[ME, 0x10, OUT]), (0, 126));
    // A symbol asked loads the module.
    symbol_info(&mut memory, 64);
    call(&ctx, &mut memory, "SymFromAddr", &[ME, KERNEL32 + 0x1200, DISP, INFO]);
    memory.put32(OUT, 0x690);
    call(&ctx, &mut memory, "SymGetModuleInfo64", &[ME, KERNEL32 + 0x10, OUT]);
    assert_eq!(memory.u32_at(OUT + 32), 4);
}

#[test]
fn a_symbol_is_the_nearest_export_below_sized_to_the_next() {
    let (ctx, mut memory) = process(true);
    call(&ctx, &mut memory, "SymInitialize", &[ME, 0, 1]);
    symbol_info(&mut memory, 64);
    assert_eq!(call(&ctx, &mut memory, "SymFromAddr", &[ME, ALPHA, DISP, INFO]), (1, 0));
    assert_eq!(memory.u64_at(DISP), 0);
    assert_eq!(memory.u32_at(INFO), 88, "SizeOfStruct kept");
    assert_eq!(memory.u32_at(INFO + 4), 0, "TypeIndex");
    assert_eq!(memory.u32_at(INFO + 24), 1, "Index: its place by name");
    assert_eq!(memory.u32_at(INFO + 28), 12, "Size: to probe_beta");
    assert_eq!(memory.u64_at(INFO + 32), 0, "ModBase 0");
    assert_eq!(memory.u32_at(INFO + 40), 0x200, "SYMFLAG_EXPORT");
    assert_eq!(memory.u64_at(INFO + 48), 0, "Value");
    assert_eq!(memory.u64_at(INFO + 56), ALPHA);
    assert_eq!((memory.u32_at(INFO + 64), memory.u32_at(INFO + 68)), (0, 0), "Register, Scope");
    assert_eq!(memory.u32_at(INFO + 72), 10, "SymTagPublicSymbol");
    assert_eq!(memory.u32_at(INFO + 76), 11, "NameLen");
    assert_eq!(name_at(&memory, INFO + 84, 13), b"probe_alpha\0\xCC");
    assert!(measured(X64, "SymFromAddr alpha max=64 -> 1 err=0 name=\"probe_alpha\" namelen=11 disp=0 size=12 flags=0x200 tag=10 index=1 typeindex=0 modbase=0 address=a-disp value=0 register=0 scope=0 sizeofstruct=88"));
    assert!(measured(X64, "  name bytes: 70 72 6f 62 65 5f 61 6c 70 68 61 00 cc cc cc cc cc cc cc cc cc cc cc cc cc cc cc cc cc cc cc cc cc cc cc cc cc cc cc cc"));

    // Inside it, and past the last export (to the module's end).
    symbol_info(&mut memory, 64);
    assert_eq!(call(&ctx, &mut memory, "SymFromAddr", &[ME, BETA + 3, DISP, INFO]), (1, 0));
    assert_eq!((memory.u64_at(DISP), memory.u64_at(INFO + 56), memory.u32_at(INFO + 24)), (3, BETA, 2));
    symbol_info(&mut memory, 64);
    call(&ctx, &mut memory, "SymFromAddr", &[ME, DATA, DISP, INFO]);
    assert_eq!((memory.u32_at(INFO + 28), memory.u32_at(INFO + 24)), (0, 3), "the last: size 0");
    symbol_info(&mut memory, 64);
    call(&ctx, &mut memory, "SymFromAddr", &[ME, PROGRAM + u64::from(IMAGE_SIZE) - 1, DISP, INFO]);
    assert_eq!(memory.u64_at(DISP), u64::from(IMAGE_SIZE) - 1 - 0x4000);
    assert!(measured(X64, "SymFromAddr data max=64 -> 1 err=0 name=\"probe_data\" namelen=10 disp=0 size=0 flags=0x200 tag=10 index=3 typeindex=0 modbase=0 address=a-disp value=0 register=0 scope=0 sizeofstruct=88"));
    // (The displacement is the build's own: past the last export.)
    assert!(X64.lines().any(|l| l.starts_with("SymFromAddr main image end-1 max=64 -> 1 err=0 name=\"probe_data\" namelen=10 disp=") && l.ends_with(" size=0 flags=0x200 tag=10 index=3 typeindex=0 modbase=0 address=a-disp value=0 register=0 scope=0 sizeofstruct=88")));

    // Before the first export: none, the displacement 0; outside every
    // module: ERROR_MOD_NOT_FOUND, the displacement left.
    memory.put64(DISP, 0xAAAA);
    assert_eq!(call(&ctx, &mut memory, "SymFromAddr", &[ME, PROGRAM + 0x100, DISP, INFO]), (0, 487));
    assert_eq!(memory.u64_at(DISP), 0);
    memory.put64(DISP, 0xAAAA);
    assert_eq!(call(&ctx, &mut memory, "SymFromAddr", &[ME, 0x10, DISP, INFO]), (0, 126));
    assert_eq!(memory.u64_at(DISP), 0xAAAA);
    assert!(measured(X64, "SymFromAddr base+0x100 max=64 -> 0 err=487 disp=set"));
    assert!(measured(X64, "SymFromAddr 0x10 max=64 -> 0 err=126 disp=untouched"));
}

#[test]
fn a_name_is_cut_to_max_name_len_without_its_terminator() {
    let (ctx, mut memory) = process(false);
    call(&ctx, &mut memory, "SymInitialize", &[ME, 0, 1]);
    for (max, bytes, length) in [(4u32, &b"prob\xCC"[..], 4u32), (10, b"probe_alph\xCC", 10), (11, b"probe_alpha\xCC", 11), (0, b"\0\0\xCC", 0)] {
        symbol_info(&mut memory, max);
        assert_eq!(call(&ctx, &mut memory, "SymFromAddr", &[ME, ALPHA, DISP, INFO]), (1, 0));
        assert_eq!(name_at(&memory, INFO + 84, bytes.len()), bytes, "max {max}");
        assert_eq!(memory.u32_at(INFO + 76), length);
    }
    for line in ["  name bytes: 70 72 6f 62 cc cc", "  name bytes: 70 72 6f 62 65 5f 61 6c 70 68 61 cc cc", "  name bytes: 00 00"] {
        assert!(measured(X86, line), "{line}");
    }
    // SYMBOL_INFOW: the name in UTF-16.
    symbol_info(&mut memory, 200);
    assert_eq!(call(&ctx, &mut memory, "SymFromAddrW", &[ME, ALPHA, DISP, INFO]), (1, 0));
    assert_eq!(name_at(&memory, INFO + 84, 6), [b'p', 0, b'r', 0, b'o', 0]);
    assert_eq!(memory.u32_at(INFO + 76), 11);
    assert!(measured(X86, "SymFromAddrW alpha -> 1 err=0 name=\"probe_alpha\" namelen=11 disp=0 flags=0x200 tag=10"));
}

#[test]
fn imagehlp_symbol64_and_sym_from_name() {
    let (ctx, mut memory) = process(true);
    call(&ctx, &mut memory, "SymInitialize", &[ME, 0, 1]);
    memory.put(OUT, &[0x41; 0x80]);
    memory.put32(OUT, 32);
    memory.put32(OUT + 24, 100);
    assert_eq!(call(&ctx, &mut memory, "SymGetSymFromAddr64", &[ME, BETA + 3, DISP, OUT]), (1, 0));
    assert_eq!((memory.u64_at(OUT + 8), memory.u32_at(OUT + 16), memory.u32_at(OUT + 20)), (BETA, 0x1300 - 0x101C, 0x200));
    assert_eq!(name_at(&memory, OUT + 28, 11), b"probe_beta\0");
    assert_eq!(memory.u64_at(DISP), 3);
    memory.put32(OUT + 24, 3);
    memory.put(OUT + 28, &[0x41; 8]);
    assert_eq!(call(&ctx, &mut memory, "SymGetSymFromAddr64", &[ME, BETA, 0, OUT]), (1, 0), "no displacement asked");
    assert_eq!(name_at(&memory, OUT + 28, 5), b"pro\x41\x41");
    assert!(measured(X64, "SymGetSymFromAddr64 beta max=3 -> 1 name bytes 70 72 6f 41 41"));
    assert!(measured(X64, "SymGetSymFromAddr64 beta disp=NULL -> 1 err=0"));
    assert_eq!(call(&ctx, &mut memory, "SymGetSymFromAddr64", &[ME, 0x10, DISP, OUT]), (0, 126));

    // By name: found, ERROR_INVALID_PARAMETER left; by module!name.
    symbol_info(&mut memory, 100);
    let name = text(&mut memory, 0xB000, "probe_beta");
    assert_eq!(call(&ctx, &mut memory, "SymFromName", &[ME, name, INFO]), (1, 87));
    assert_eq!((memory.u64_at(INFO + 56), memory.u32_at(INFO + 40), memory.u32_at(INFO + 72)), (BETA, 0x200, 10));
    let qualified = text(&mut memory, 0xB100, "dbg1613-x64!probe_alpha");
    assert_eq!(call(&ctx, &mut memory, "SymFromName", &[ME, qualified, INFO]), (1, 87));
    assert_eq!(memory.u64_at(INFO + 56), ALPHA);
    let none = text(&mut memory, 0xB200, "no_such_symbol_1613");
    assert_eq!(call(&ctx, &mut memory, "SymFromName", &[ME, none, INFO]), (0, 126));
    assert!(measured(X64, "SymFromName probe_beta -> 1 err=87 name=\"probe_beta\" address=beta flags=0x200 tag=10"));
    assert!(measured(X64, "SymFromName none -> 0 err=126"));

    // No line numbers: in a module ERROR_INVALID_ADDRESS, else
    // ERROR_MOD_NOT_FOUND; the displacement left.
    memory.put32(DISP, 0xAAAA);
    assert_eq!(call(&ctx, &mut memory, "SymGetLineFromAddr64", &[ME, ALPHA, DISP, OUT]), (0, 487));
    assert_eq!(memory.u32_at(DISP), 0xAAAA);
    assert_eq!(call(&ctx, &mut memory, "SymGetLineFromAddrW64", &[ME, ALPHA, DISP, OUT]), (0, 487));
    assert_eq!(call(&ctx, &mut memory, "SymGetLineFromAddr64", &[ME, 0x10, DISP, OUT]), (0, 126));
    assert!(measured(X64, "SymGetLineFromAddr64 alpha -> 0 err=487 disp=untouched"));
    assert!(measured(X86, "SymGetLineFromAddr64 0x10 -> 0 err=126"));
}

#[test]
fn the_nearest_export_and_its_size() {
    let list = |pairs: &[(&str, u64)]| -> Vec<Export> {
        pairs.iter().enumerate().map(|(i, (name, address))| Export { name: (*name).into(), address: *address, index: i as u32 + 1 }).collect()
    };
    // Two names at one place: the first by name (x86's NtClose).
    let exports = list(&[("NtClose", 0x1000), ("Other", 0x1010), ("ZwClose", 0x1000)]);
    let (export, size, offset) = symbol_at(&exports, 0x1004).unwrap();
    assert_eq!((export.name.as_str(), size, offset), ("NtClose", 0x10, 4));
    assert!(measured(X86, "SymFromAddr ntdll NtClose max=64 -> 1 err=0 name=\"NtClose\" namelen=7 disp=0 size=16 flags=0x200 tag=10 index=264 typeindex=0 modbase=0 address=a-disp value=0 register=0 scope=0 sizeofstruct=88"));
    assert_eq!(symbol_at(&exports, 0xFFF), None);
}

#[test]
fn enumerate_loaded_modules_calls_back_with_each_path_base_and_size() {
    for wide in [true, false] {
        let (ctx, mut memory) = process(wide);
        assert_eq!(call(&ctx, &mut memory, "EnumerateLoadedModules64", &[ME, 0x5000, 0x77]), (1, 0xBEEF), "the last error left");
        let calls = core::mem::take(&mut memory.calls);
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].2, PROGRAM_PATH, "the program first, its whole path");
        assert_eq!(calls[1].2, "C:\\Windows\\System32\\KERNEL32.DLL");
        if wide {
            assert_eq!(calls[0].1[1..], [PROGRAM, u64::from(IMAGE_SIZE), 0x77]);
        } else {
            // A 32-bit callback: the DWORD64 base in two slots.
            assert_eq!(calls[0].1[1..], [PROGRAM, 0, u64::from(IMAGE_SIZE), 0x77]);
        }
        // FALSE from the callback ends it.
        memory.answers = vec![0];
        assert_eq!(call(&ctx, &mut memory, "EnumerateLoadedModulesW64", &[ME, 0x5000, 0]).0, 1);
        assert_eq!(memory.calls.len(), 1);
        assert_eq!(memory.calls[0].2, PROGRAM_PATH, "W: UTF-16");
        memory.calls.clear();
        assert_eq!(call(&ctx, &mut memory, "EnumerateLoadedModules64", &[0x1234, 0x5000, 0]), (0, 0xC000_000B));
        assert!(memory.calls.is_empty());
    }
    assert!(measured(X64, "EnumerateLoadedModules64 -> 1 err=48879 count>3=1"));
    assert!(measured(X64, "  EnumerateLoadedModules64 #0 name=\"dbg1613-x64.exe\" full=1 base=module size=image"));
    assert!(measured(X64, "EnumerateLoadedModules64 stop -> 1 err=48879 calls=1"));
    assert!(measured(X64, "EnumerateLoadedModules64 bad handle -> 0 err=3221225483 calls=0"));
}

#[test]
fn sym_enumerate_modules_names_the_sessions_modules() {
    let (ctx, mut memory) = process(true);
    call(&ctx, &mut memory, "SymInitialize", &[ME, 0, 1]);
    assert_eq!(call(&ctx, &mut memory, "SymEnumerateModules64", &[ME, 0x5000, 0x77]), (1, 0));
    let names: Vec<&str> = memory.calls.iter().map(|c| c.2.as_str()).collect();
    assert_eq!(names, ["dbg1613-x64", "KERNEL32"]);
    assert_eq!(memory.calls[0].1[1..], [PROGRAM, 0x77]);
    assert!(measured(X64, "  SymEnumerateModules64 #0 name=\"dbg1613-x64\" base=self"));
    assert!(measured(X64, "  SymEnumerateModules64 #2 name=\"KERNEL32\" base=other"));
}

#[test]
fn imagehlp_api_version_is_the_programs_and_the_ex_one_dbghelps() {
    let (ctx, mut memory) = process(true);
    let app = call(&ctx, &mut memory, "ImagehlpApiVersion", &[]).0;
    assert_eq!(name_at(&memory, app, 8), [4, 0, 0, 0, 5, 0, 0, 0]);
    memory.put(0xB000, &[6, 0, 1, 0, 11, 0, 0, 0]);
    let own = call(&ctx, &mut memory, "ImagehlpApiVersionEx", &[0xB000]).0;
    assert_ne!(own, 0xB000);
    assert_eq!(name_at(&memory, own, 8), [4, 0, 0, 0, 5, 0, 0, 0]);
    assert_eq!(call(&ctx, &mut memory, "ImagehlpApiVersion", &[]).0, app);
    assert_eq!(name_at(&memory, app, 8), [6, 0, 1, 0, 11, 0, 0, 0]);
    assert!(measured(X64, "ImagehlpApiVersionEx(6.1.11) -> 4.0.5 reserved=0"));
    assert!(measured(X64, "ImagehlpApiVersion after -> 6.1.11 reserved=0"));
}

#[test]
fn sym_set_options_answers_what_it_set() {
    let (ctx, mut memory) = process(true);
    assert_eq!(call(&ctx, &mut memory, "SymSetOptions", &[0x16]).0, 0x16);
    assert_eq!(call(&ctx, &mut memory, "SymSetOptions", &[0xFFFF_FFFF]).0, 0xFFFF_FFFF);
    assert_eq!(call(&ctx, &mut memory, "SymGetOptions", &[]).0, 0xFFFF_FFFF);
    assert!(measured(X64, "SymSetOptions(0x16) -> 0x16"));
}

#[test]
fn make_sure_directory_path_exists_makes_the_folders_before_the_last_backslash() {
    assert_eq!(folders("C:\\t\\otw1613\\a\\b\\"), ["C:\\t", "C:\\t\\otw1613", "C:\\t\\otw1613\\a", "C:\\t\\otw1613\\a\\b"]);
    assert_eq!(folders("C:\\t\\c\\d\\file.txt"), ["C:\\t", "C:\\t\\c", "C:\\t\\c\\d"]);
    // `/` separates nothing.
    assert_eq!(folders("C:\\t\\otw1613/s1/s2/"), ["C:\\t"]);
    assert!(measured(X64, "MakeSureDirectoryPathExists slashes -> 1 err=3 s2=ffffffff"));
    let (ctx, mut memory) = process(true);
    let empty = text(&mut memory, 0xB000, "");
    assert_eq!(call(&ctx, &mut memory, "MakeSureDirectoryPathExists", &[empty]), (0, 87));
    assert!(measured(X64, "MakeSureDirectoryPathExists empty -> 0 err=87"));
}

#[test]
fn image_directory_entry_to_data_finds_a_directory_in_the_image_or_its_file() {
    let mut memory = Memory::new(true);
    image(&mut memory, PROGRAM, true, EXPORTS, &[]);
    memory.put32(0x8000, 0);
    let mapped = directory_entry(&mut memory, PROGRAM, true, 0, 0x8000, 0x8008);
    assert_eq!(mapped, PROGRAM + 0x3000);
    assert_eq!(memory.u32_at(0x8000), 0x400);
    let section = memory.u64_at(0x8008);
    assert_eq!(name_at(&memory, section, 5), b".text");
    // As a file: the section's raw data (0x400 for 0x1000).
    assert_eq!(directory_entry(&mut memory, PROGRAM, false, 0, 0x8000, 0), PROGRAM + 0x400 + 0x2000);
    // A directory not there, or past the count.
    assert_eq!(directory_entry(&mut memory, PROGRAM, true, 1, 0x8000, 0), 0);
    assert_eq!(directory_entry(&mut memory, PROGRAM, true, 16, 0x8000, 0), 0);
}

#[test]
fn undecorate_symbol_name_writes_the_readable_name_cut_to_the_buffer() {
    let (ctx, mut memory) = process(true);
    let name = text(&mut memory, 0xB000, "?Method@Class@@QAEXXZ");
    assert_eq!(call(&ctx, &mut memory, "UnDecorateSymbolName", &[name, OUT, 512, 0]), (43, 0xBEEF));
    assert_eq!(name_at(&memory, OUT, 44), [&b"public: void __thiscall Class::Method(void)"[..], &[0]].concat());
    let short = text(&mut memory, 0xB100, "?f@@YAHH@Z");
    memory.put(OUT, b"ZZZZZZZZ");
    assert_eq!(call(&ctx, &mut memory, "UnDecorateSymbolName", &[short, OUT, 5, 0]).0, 3);
    assert_eq!(name_at(&memory, OUT, 6), b"int\0ZZ");
    assert_eq!(call(&ctx, &mut memory, "UnDecorateSymbolName", &[short, OUT, 0, 0]), (0, 87));
    assert_eq!(call(&ctx, &mut memory, "UnDecorateSymbolName", &[0, OUT, 8, 0]), (0, 87));
    let lone = text(&mut memory, 0xB200, "?");
    assert_eq!(call(&ctx, &mut memory, "UnDecorateSymbolName", &[lone, OUT, 8, 0]), (0, 87));
    memory.put(0xB300, &"?Method@Class@@QAEXXZ".encode_utf16().chain(Some(0)).flat_map(u16::to_le_bytes).collect::<Vec<u8>>());
    assert_eq!(call(&ctx, &mut memory, "UnDecorateSymbolNameW", &[0xB300, OUT, 256, 0]).0, 43);
    assert_eq!(name_at(&memory, OUT, 4), [b'p', 0, b'u', 0]);
    for line in ["UnDecorate size=0 -> 0 err=87", "UnDecorate NULL -> 0 err=87", "UnDecorateW -> 43 err=48879 \"public: void __thiscall Class::Method(void)\""] {
        assert!(measured(X64, line), "{line}");
    }
}
