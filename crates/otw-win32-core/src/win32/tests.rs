//! Tests of the module root: the heap, processors, DLL names, routing tables and argument counts.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::{input_delay_take, is_rust_backed_dll, GuiState, RawInput};

#[test]
fn get_command_line_a_gives_best_fits() {
    // #707 (with #726): the command line's narrow form is the code
    // page's with best fits, as WideCharToMultiByte(CP_ACP, 0) gives it.
    use crate::kernel::syscall::ImportPolicy;
    assert_eq!(super::Win32Imports.narrow("a.exe Żółw 漢.txt"), b"a.exe Z\xF3lw ?.txt");
}

#[test]
fn a_heap_block_is_the_size_asked_for_and_takes_16_byte_units() {
    // #656: HeapSize, GlobalSize and _msize give the size asked for;
    // the block takes it rounded up to 16 bytes, room it can grow
    // into where it is.
    let heap = crate::win32::GuestHeap::default();
    let a = heap.alloc(42).unwrap();
    let b = heap.alloc(0).unwrap();
    let c = heap.alloc(1).unwrap();
    assert_eq!((heap.size_of(a), heap.extent_of(a)), (Some(42), Some(48)));
    assert_eq!((heap.size_of(b), heap.extent_of(b)), (Some(0), Some(16)), "0 bytes: a block of its own");
    assert_eq!(b, a + 48);
    assert_eq!(c, b + 16);
    assert_eq!(heap.blocks(), vec![(a, 48), (b, 16), (c, 16)], "what each takes");
    assert_eq!(heap.block_containing(a + 47), Some(a));
    // In place up to what it takes, not past it.
    assert!(heap.resize_in_place(a, 48));
    assert_eq!(heap.size_of(a), Some(48));
    assert!(heap.resize_in_place(a, 3));
    assert_eq!(heap.size_of(a), Some(3));
    assert!(!heap.resize_in_place(a, 49));
    assert_eq!(heap.size_of(a), Some(3), "unchanged");
    assert!(!heap.resize_in_place(a + 16, 1), "no block there");
    // Freed, its whole extent is free again.
    assert!(heap.free(a));
    assert_eq!(heap.size_of(a), None);
    assert_eq!(heap.alloc(48), Some(a));
}

#[test]
fn a_heap_block_takes_the_shortest_free_range_it_fits_in() {
    // #2981: the shortest, the lowest of equals; the holes a program left
    // are filled before the rest of the heap is cut.
    let heap = crate::win32::GuestHeap::default();
    let blocks: Vec<u32> = [64, 16, 32, 16, 48, 16, 32, 16].iter().map(|&size| heap.alloc(size).unwrap()).collect();
    for hole in [0, 2, 4, 6] {
        assert!(heap.free(blocks[hole]));
    }
    assert_eq!(heap.alloc(30), Some(blocks[2]), "32 bytes fit exactly, twice: the lower");
    assert_eq!(heap.alloc(32), Some(blocks[6]));
    assert_eq!(heap.alloc(33), Some(blocks[4]));
    assert_eq!(heap.alloc(16), Some(blocks[0]), "a longer one is cut");
    assert_eq!(heap.alloc(48), Some(blocks[0] + 16), "and its rest is free");
    // Freed neighbours are one range again.
    for block in [blocks[1], blocks[2], blocks[3]] {
        assert!(heap.free(block));
    }
    assert_eq!(heap.alloc(64), Some(blocks[1]));
}

#[test]
fn a_heap_with_many_small_holes_finds_a_larger_block_at_once() {
    // #2981: every malloc walked all the holes before the first that was
    // long enough; so many of them took PrusaSlicer's main thread minutes.
    let heap = crate::win32::GuestHeap::default();
    let blocks: Vec<u32> = (0..100_000).map(|_| heap.alloc(16).unwrap()).collect();
    for block in blocks.iter().step_by(2) {
        assert!(heap.free(*block));
    }
    let last = *blocks.last().unwrap();
    for i in 0..50_000 {
        assert_eq!(heap.alloc(32), Some(last + 16 + 32 * i));
    }
    assert!(heap.free(blocks[1]));
    assert_eq!(heap.alloc(48), Some(blocks[0]), "three joined");
}

#[test]
fn the_runner_tells_a_program_of_the_host_processors_its_threads_run_on() {
    use super::{runner_processors, RUNNER_MOST_PROCESSORS};
    // OTW_PARALLEL_THREADS=1: each guest thread on a host thread of its
    // own. Told of one, VLC decoded H.264 on one thread (#435).
    assert_eq!(runner_processors(Some("1"), 4), 4);
    assert_eq!(runner_processors(Some("yes"), 2), 2);
    // At most eight, however many the host has.
    assert_eq!(runner_processors(Some("1"), 20), RUNNER_MOST_PROCESSORS);
    assert_eq!(RUNNER_MOST_PROCESSORS, 8);
    // Never none.
    assert_eq!(runner_processors(Some("1"), 0), 1);
    // Taking turns on one host thread (unset or "0"): one, whatever
    // the host has.
    assert_eq!(runner_processors(None, 20), 1);
    assert_eq!(runner_processors(Some("0"), 20), 1);
}

#[test]
fn a_new_process_starts_with_the_machine_s_processors() {
    // (The unit tests run without OTW_PARALLEL_THREADS: one.)
    assert_eq!(super::SharedState::default().processors, super::machine_processors());
    if std::env::var_os("OTW_PARALLEL_THREADS").is_none() {
        assert_eq!(super::machine_processors(), 1);
    }
}

#[test]
fn a_dll_name_is_lowered_without_allocating() {
    use super::{api_set_host, AsciiLower};
    // Every system call's dispatch looks its DLL's name up several
    // times; each `to_ascii_lowercase` was a heap allocation (#390).
    let (found, made) = crate::kernel::sized::TestHeap::counted(|| {
        let lower = AsciiLower::new("API-MS-Win-Core-Synch-L1-2-0.DLL");
        (lower.as_str() == "api-ms-win-core-synch-l1-2-0.dll", api_set_host("KernelBase.dll"), api_set_host("api-ms-win-crt-math-l1-1-0.dll"))
    });
    assert_eq!(found, (true, Some("KERNEL32.dll"), Some("ucrtbase.dll")));
    assert_eq!(made, 0);
    assert_eq!(crate::kernel::sized::TestHeap::counted(|| api_set_host("USER32.dll")), (None, 0));
    assert_eq!(crate::kernel::sized::TestHeap::counted(|| crate::win32::ole::arg_count("KERNEL32.dll", &crate::kernel::pe::ImportName::ByName("GetTickCount".into())).is_none()).0, true);
    // Past the inline buffer: still lowered, on the heap.
    let long = "X".repeat(AsciiLower::INLINE + 1);
    assert_eq!(&*AsciiLower::new(&long), "x".repeat(AsciiLower::INLINE + 1));
    assert_eq!(AsciiLower::new("Ünï.DLL").as_str(), "Ünï.dll", "non-ASCII stays as it is");
}

#[test]
fn otw_fail_api_names_a_function_and_its_value() {
    use super::fail_api::{injected, parse};
    use crate::kernel::pe::ImportName;
    assert_eq!(parse("CreateILockBytesOnHGlobal=0x80004005"), Some(("CreateILockBytesOnHGlobal".into(), 0x8000_4005)));
    assert_eq!(parse("GetVersion=42"), Some(("GetVersion".into(), 42)));
    // Not Name=value, or a value that is no number: nothing fails.
    for bad in ["", "GetVersion", "GetVersion=", "GetVersion=0x", "GetVersion=0xZZ", "GetVersion=-1", "GetVersion=x"] {
        assert_eq!(parse(bad), None, "{bad:?}");
    }
    let spec = parse("GetVersion=7");
    let by_name = |n: &str| ImportName::ByName(n.into());
    assert_eq!(injected(spec.as_ref(), &by_name("GetVersion")), Some(7));
    assert_eq!(injected(spec.as_ref(), &by_name("GetVersionExA")), None);
    assert_eq!(injected(spec.as_ref(), &ImportName::Ordinal(7)), None);
    assert_eq!(injected(None, &by_name("GetVersion")), None);
}

#[test]
fn the_64_bit_unwinder_is_implemented() {
    // NTDLL's export table lists what has an implementation: programs
    // look these up there (and their imports are not missing).
    use crate::kernel::pe::ImportName;
    for name in ["RtlLookupFunctionEntry", "RtlVirtualUnwind", "RtlCaptureContext", "RtlUnwindEx"] {
        assert!(super::has_implementation("ntdll.dll", &ImportName::ByName(name.into())), "{name}");
        assert!(super::has_implementation("KERNEL32.dll", &ImportName::ByName(name.into())), "{name}");
    }
}

#[test]
fn functions_64_bit_programs_call_by_another_name_are_implemented() {
    // x64 serves SetWindowLongPtrW by SetWindowLongW: the runner's
    // "missing implementations" line must not list it (#768).
    use crate::kernel::pe::ImportName;
    for name in [
        "GetWindowLongPtrW", "GetWindowLongPtrA", "SetWindowLongPtrW", "SetWindowLongPtrA",
        "GetClassLongPtrW", "GetClassLongPtrA", "SetClassLongPtrW", "SetClassLongPtrA",
    ] {
        assert!(super::has_implementation("USER32.dll", &ImportName::ByName(name.into())), "{name}");
    }
    assert!(!super::has_implementation("USER32.dll", &ImportName::ByName("SetWindowLongPtrX".into())));
}

#[test]
fn str_str_w_finds_with_and_without_case() {
    let w = |t: &str| t.encode_utf16().collect::<Vec<u16>>();
    let find = super::shlwapi::find_wide;
    assert_eq!(find(&w("Mozilla Firefox"), &w("FIREFOX"), true), Some(8));
    assert_eq!(find(&w("Mozilla Firefox"), &w("FIREFOX"), false), None);
    assert_eq!(find(&w("Mozilla Firefox"), &w("Fire"), false), Some(8));
    assert_eq!(find(&w("ŻÓŁW"), &w("żół"), true), Some(0));
    assert_eq!(find(&w("abc"), &w(""), true), None);
    assert_eq!(find(&w("ab"), &w("abc"), true), None);
}

#[test]
fn nt_programs_run_under_wow64() {
    struct One(std::collections::BTreeMap<u32, u8>);
    impl super::GuestMemory for One {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            Some((0..len as u32).map(|i| self.0.get(&(va + i)).copied().unwrap_or(0)).collect())
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            for (i, &b) in bytes.iter().enumerate() {
                self.0.insert(va + i as u32, b);
            }
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
    }
    let ctx = super::ApiContext::default();
    let mut memory = One(Default::default());
    let wow64 = |ctx: &super::ApiContext, memory: &mut One| {
        super::nt::call(ctx, memory, "IsWow64Process", &[u32::MAX as u64, 0x100]);
        super::GuestMemory::read_u32(memory, 0x100)
    };
    // A Windows 95 program: no WOW64.
    assert_eq!(wow64(&ctx, &mut memory), Some(0));
    ctx.shared.borrow_mut().needs_nt = true;
    assert_eq!(wow64(&ctx, &mut memory), Some(1));
    assert_eq!(super::arg_count("KERNEL32.dll", &super::ImportName::ByName("IsWow64Process".into())), Some(2));
}

#[test]
fn nt_functions_32_bit_programs_call() {
    let by_name = |name: &str| super::arg_count("KERNEL32.dll", &super::ImportName::ByName(name.into()));
    assert_eq!(by_name("GetFileInformationByHandle"), Some(2));
    assert_eq!(by_name("CreateHardLinkW"), Some(3));
    assert_eq!(by_name("GlobalMemoryStatusEx"), Some(1));
    // The MSYS2 runtime's GetProcAddress of ADVAPI32's LSA functions (#1894).
    let advapi = |name: &str| super::arg_count("ADVAPI32.dll", &super::ImportName::ByName(name.into()));
    assert_eq!(advapi("LsaOpenPolicy"), Some(4));
    assert_eq!(advapi("LsaClose"), Some(1));
    assert_eq!(advapi("LsaFreeMemory"), Some(1));
}

/// A 32-bit stdcall function pops its arguments: a wrong count leaves
/// the caller's stack off by four bytes for each one (Notepad++ lost its
/// saved ESI after DestroyCaret popped one it was never given).
#[test]
fn stdcall_argument_counts_match_windows() {
    let count = |dll: &str, name: &str| super::arg_count(dll, &super::ImportName::ByName(name.into()));
    for (dll, name, expected) in [
        ("USER32.dll", "DestroyCaret", 0),
        ("USER32.dll", "HideCaret", 1),
        ("USER32.dll", "CreateCaret", 4),
        ("KERNEL32.dll", "VirtualQuery", 3),
        ("KERNEL32.dll", "FreeLibraryAndExitThread", 2),
        ("KERNEL32.dll", "UnregisterApplicationRestart", 0),
        ("KERNEL32.dll", "WriteProfileSectionA", 2),
        ("KERNEL32.dll", "WriteProfileSectionW", 2),
        ("KERNEL32.dll", "WritePrivateProfileSectionW", 3),
        // COMCTL32's: `otw-vm`'s `leaves::tests` (#405).
    ] {
        assert_eq!(count(dll, name), Some(expected), "{dll}!{name}");
    }
}

/// Win95 Notepad loads a file and calls it binary unless lstrlenA of
/// the text is the file's size: a 10 KB INF file must measure 10 KB.
#[test]
fn ansi_string_functions_take_strings_longer_than_a_page() {
    #[derive(Default)]
    struct Sparse(std::collections::BTreeMap<u32, u8>);
    impl super::GuestMemory for Sparse {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            Some((0..len as u32).map(|i| self.0.get(&(va + i)).copied().unwrap_or(0)).collect())
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            for (i, &b) in bytes.iter().enumerate() {
                self.0.insert(va + i as u32, b);
            }
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
    }
    let ctx = super::ApiContext::default();
    let mut memory = Sparse::default();
    let text = vec![b'x'; 10452];
    let _ = super::GuestMemory::write_bytes(&mut memory, 0x0080_2010, &[&text[..], b"\0"].concat());
    let call = |memory: &mut Sparse, name: &str, args: &[u32]| {
        super::dispatch_with_memory(&ctx, memory, "KERNEL32.dll", &super::ImportName::ByName(name.into()), args, 0)
            .expect(name)
            .value
    };
    assert_eq!(call(&mut memory, "lstrlenA", &[0x0080_2010]), 10452);
    call(&mut memory, "lstrcpyA", &[0x0090_0000, 0x0080_2010]);
    assert_eq!(call(&mut memory, "lstrlenA", &[0x0090_0000]), 10452);
    call(&mut memory, "lstrcatA", &[0x0090_0000, 0x0080_2010]);
    assert_eq!(call(&mut memory, "lstrlenA", &[0x0090_0000]), 2 * 10452);
}

/// cubeb (Firefox's audio library) turns the device ID it is given into
/// a wide string, and a null ID (the default device) must come back as
/// no string: Windows fails a conversion of no string, or of 0 bytes,
/// with ERROR_INVALID_PARAMETER. An empty string instead made it ask
/// for the device "" and the page's <audio> stayed silent (#145).
#[test]
fn converting_no_string_fails_rather_than_giving_an_empty_one() {
    #[derive(Default)]
    struct Sparse(std::collections::BTreeMap<u32, u8>);
    impl super::GuestMemory for Sparse {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            Some((0..len as u32).map(|i| self.0.get(&(va + i)).copied().unwrap_or(0)).collect())
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            for (i, &b) in bytes.iter().enumerate() {
                self.0.insert(va + i as u32, b);
            }
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
    }
    let ctx = super::ApiContext::default();
    let mut memory = Sparse::default();
    let _ = super::GuestMemory::write_bytes(&mut memory, 0x1000, b"{0.0.0}\0");
    let _ = super::GuestMemory::write_bytes(&mut memory, 0x2000, &[b'a', 0, b'b', 0, 0, 0]);
    let call = |memory: &mut Sparse, name: &str, args: &[u32]| {
        super::dispatch_with_memory(&ctx, memory, "KERNEL32.dll", &super::ImportName::ByName(name.into()), args, 0)
            .expect(name)
            .value
    };
    let error = || ctx.shared.borrow().last_error;
    const CP_UTF8: u32 = 65001;
    // MultiByteToWideChar(code page, flags, source, bytes, destination, units)
    assert_eq!(call(&mut memory, "MultiByteToWideChar", &[CP_UTF8, 0, 0, u32::MAX, 0, 0]), 0);
    assert_eq!(error(), 87);
    assert_eq!(call(&mut memory, "MultiByteToWideChar", &[CP_UTF8, 0, 0x1000, 0, 0, 0]), 0);
    assert_eq!(call(&mut memory, "MultiByteToWideChar", &[CP_UTF8, 0, 0x1000, u32::MAX, 0, 0]), 8);
    assert_eq!(call(&mut memory, "MultiByteToWideChar", &[CP_UTF8, 0, 0x1000, u32::MAX, 0x3000, 8]), 8);
    assert_eq!(super::GuestMemory::read_bytes(&mut memory, 0x3000, 4), Some(vec![b'{', 0, b'0', 0]));
    // The flags, as WCTOMB.EXE measured them on Windows Server 2025
    // (10.0.26100.34034, windows-oracle runs 50307884638 and
    // 50309333321: mb-utf8-precomposed, -composite, -both, -glyphs,
    // -errinvalid, -badflag and the mb-1252- ones), #826: UTF-8 takes
    // MB_PRECOMPOSED, MB_COMPOSITE (both together too),
    // MB_USEGLYPHCHARS and MB_ERR_INVALID_CHARS; a flag there is not
    // is ERROR_INVALID_FLAGS.
    const MB_PRECOMPOSED: u32 = 1;
    for flags in [MB_PRECOMPOSED, 2, 3, 4, 8] {
        assert_eq!(call(&mut memory, "MultiByteToWideChar", &[CP_UTF8, flags, 0x1000, u32::MAX, 0, 0]), 8, "{flags}");
    }
    assert_eq!(call(&mut memory, "MultiByteToWideChar", &[CP_UTF8, 0x10, 0x1000, u32::MAX, 0, 0]), 0);
    assert_eq!(error(), 1004, "ERROR_INVALID_FLAGS");
    // A code page takes each of them but not MB_PRECOMPOSED and
    // MB_COMPOSITE together.
    for flags in [MB_PRECOMPOSED, 2, 4, 8] {
        assert_eq!(call(&mut memory, "MultiByteToWideChar", &[1252, flags, 0x1000, u32::MAX, 0, 0]), 8, "{flags}");
    }
    for flags in [3, 0x10] {
        ctx.shared.borrow_mut().last_error = 0;
        assert_eq!(call(&mut memory, "MultiByteToWideChar", &[1252, flags, 0x1000, u32::MAX, 0, 0]), 0, "{flags}");
        assert_eq!(error(), 1004, "{flags}");
    }
    // MB_USEGLYPHCHARS: an OEM code page's control bytes as the
    // characters they are drawn as (mb-437-glyphs, mb-oemcp-glyphs,
    // mb-850-glyphs; with MB_PRECOMPOSED or MB_ERR_INVALID_CHARS
    // too), not Windows-1252's or UTF-8's (mb-1252-glyphs,
    // mb-utf8-glyphs).
    let _ = super::GuestMemory::write_bytes(&mut memory, 0x6000, b"\x01\x07\x0F\x14\x15\x1F\x7F");
    let glyphs: Vec<u8> = [0x263Au16, 0x2022, 0x263C, 0xB6, 0xA7, 0x25BC, 0x2302].iter().flat_map(|u| u.to_le_bytes()).collect();
    let plain: Vec<u8> = [1u16, 7, 0x0F, 0x14, 0x15, 0x1F, 0x7F].iter().flat_map(|u| u.to_le_bytes()).collect();
    for (code_page, flags, expected) in
        [(437, 4, &glyphs), (1, 4, &glyphs), (850, 4, &glyphs), (437, 5, &glyphs), (437, 12, &glyphs), (437, 0, &plain), (1252, 4, &plain), (CP_UTF8, 4, &plain)]
    {
        assert_eq!(call(&mut memory, "MultiByteToWideChar", &[code_page, flags, 0x6000, 7, 0x7000, 16]), 7, "{code_page} {flags}");
        assert_eq!(super::GuestMemory::read_bytes(&mut memory, 0x7000, 14).as_ref(), Some(expected), "{code_page} {flags}");
    }
    // OemToCharW the same (oemtocharw-glyphs).
    let _ = super::GuestMemory::write_bytes(&mut memory, 0x6000, b"\x01\x07\x0F\x14\x15\x1F\x7F\x80\0");
    let user = super::dispatch_with_memory(&ctx, &mut memory, "USER32.dll", &super::ImportName::ByName("OemToCharW".into()), &[0x6000, 0x7000], 0);
    assert_eq!(user.map(|outcome| outcome.value), Some(1));
    assert_eq!(super::GuestMemory::read_bytes(&mut memory, 0x7000, 18), Some([glyphs.as_slice(), &[0xC7, 0, 0, 0]].concat()));
    // An invalid sequence: U+FFFD, or with MB_ERR_INVALID_CHARS an
    // error (ERROR_NO_UNICODE_TRANSLATION).
    let _ = super::GuestMemory::write_bytes(&mut memory, 0x4000, b"a\xC3(b\0");
    assert_eq!(call(&mut memory, "MultiByteToWideChar", &[CP_UTF8, 0, 0x4000, u32::MAX, 0x5000, 16]), 5);
    assert_eq!(super::GuestMemory::read_bytes(&mut memory, 0x5000, 4), Some(vec![b'a', 0, 0xFD, 0xFF]));
    assert_eq!(call(&mut memory, "MultiByteToWideChar", &[CP_UTF8, 8, 0x4000, u32::MAX, 0x5000, 16]), 0);
    assert_eq!(error(), 1113, "ERROR_NO_UNICODE_TRANSLATION");
    // The ANSI code page takes its flags (MB_PRECOMPOSED).
    assert_eq!(call(&mut memory, "MultiByteToWideChar", &[0, MB_PRECOMPOSED, 0x1000, u32::MAX, 0, 0]), 8);
    // WideCharToMultiByte(code page, flags, source, units, destination, bytes, default, used)
    assert_eq!(call(&mut memory, "WideCharToMultiByte", &[CP_UTF8, 0, 0, u32::MAX, 0, 0, 0, 0]), 0);
    assert_eq!(error(), 87);
    assert_eq!(call(&mut memory, "WideCharToMultiByte", &[CP_UTF8, 0, 0x2000, 0, 0, 0, 0, 0]), 0);
    assert_eq!(call(&mut memory, "WideCharToMultiByte", &[CP_UTF8, 0, 0x2000, u32::MAX, 0, 0, 0, 0]), 3);
}

#[test]
fn free_library_and_exit_thread_ends_the_thread() {
    struct Blank;
    impl super::GuestMemory for Blank {
        fn read_bytes(&mut self, _va: u32, len: usize) -> Option<Vec<u8>> {
            Some(vec![0; len])
        }
        fn write_bytes(&mut self, _va: u32, _bytes: &[u8]) -> Option<()> {
            Some(())
        }
        fn write_u32(&mut self, _va: u32, _value: u32) -> Option<()> {
            Some(())
        }
    }
    let ctx = super::ApiContext::default();
    let name = super::ImportName::ByName("FreeLibraryAndExitThread".into());
    let outcome = super::dispatch_with_memory(&ctx, &mut Blank, "KERNEL32.dll", &name, &[0x1000_0000, 7], 0)
        .expect("FreeLibraryAndExitThread is implemented");
    assert_eq!(outcome.exit_code, Some(7));
    assert_eq!(outcome.arg_count, 2);
}

#[test]
fn rust_backed_dlls_are_excluded_from_companion_mapping() {
    for name in ["WSOCK32.dll", "wsock32.DLL", "WINSOCK.DLL", "MSVCRT20.dll"] {
        assert!(is_rust_backed_dll(name), "{name} must stay Rust-backed");
    }
    for name in ["MFC30.DLL", "MFCO30.DLL", "USER32.dll", "HELLO.EXE"] {
        assert!(!is_rust_backed_dll(name), "{name} is not a Rust-backed DLL");
    }
}

#[test]
fn input_notes_how_long_it_waited_for_the_program() {
    // The profile reports how long keys and clicks wait in a
    // program's queue: from when the queue stopped being empty to when
    // the program took the event.
    let mut gui = GuiState::default();
    gui.push_input(RawInput::Key { vk: 0x41, down: true, ch: Some(0x61), origin: None, given: None });
    gui.push_input(RawInput::Key { vk: 0x41, down: false, ch: None, origin: None, given: None });
    assert!(gui.input_since.is_some());
    let _ = input_delay_take();
    std::thread::sleep(std::time::Duration::from_millis(2));
    assert!(matches!(gui.pop_input(), Some(RawInput::Key { down: true, .. })));
    assert!(gui.input_since.is_some(), "the next one waits from now");
    assert!(matches!(gui.pop_input(), Some(RawInput::Key { down: false, .. })));
    assert!(gui.input_since.is_none());
    assert_eq!(gui.pop_input(), None);
    let (count, total, longest) = input_delay_take();
    // (Other tests' programs may take input meanwhile.)
    assert!(count >= 2 && longest >= 2000 && total >= longest, "{count} {total} {longest}");
}
