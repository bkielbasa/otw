//! The KERNEL32 functions of #2260 against Windows' answers to
//! `conf2255 k32`, as a 32-bit and a 64-bit program call them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{api, put, Sparse};
use super::{date_formats, locale_of, time_formats, Locale};
use crate::win32::ntdll_more::testing::{answer, both};
use crate::win32::{ApiContext, GuestMemory};

const K32: &str = "KERNEL32.dll";
const OUT: u32 = 0x3_0000;
/// No handle (the probe's is a number that is none; OTW's GetFileType
/// in a test process knows NULL as none).
const BAD: u32 = 0;

/// The call's value and the last error after it (0xBEEF when it set none),
/// as the probe prints them: `V error E`.
fn tried(ctx: &ApiContext, m: &mut Sparse, dll: &str, name: &str, args: &[u32]) -> String {
    ctx.shared.borrow_mut().last_error = 0xBEEF;
    let value = api(ctx, m, dll, name, args);
    format!("{value} error {}", ctx.shared.borrow().last_error)
}

/// A line's `V error E` (what follows it left out).
fn value_and_error(line: &str) -> String {
    let at = line.find("error ").unwrap();
    let end = line[at + 6..].find(' ').map_or(line.len(), |end| at + 6 + end);
    let start = line[..at].trim_end().rfind(' ').map_or(0, |start| start + 1);
    line[start..end].to_string()
}

/// The formats as the probe prints an enumeration: ` [a] [b] = 1 error 48879`.
fn listed(formats: Result<Vec<String>, u32>) -> String {
    match formats {
        Ok(formats) => format!("{} = 1 error 48879", formats.iter().map(|f| format!("[{f}]")).collect::<Vec<_>>().join(" ")),
        Err(code) => format!("= 0 error {code}"),
    }
}

#[test]
fn the_time_formats_are_windows_and_the_short_ones_are_the_w_functions() {
    for (_, _, windows) in both() {
        for flags in [0u32, 2, 1, 0x8000_0000, 4] {
            for (function, wide) in [("EnumTimeFormatsA", false), ("EnumTimeFormatsW", true)] {
                let formats = time_formats(Locale::English, flags, wide).map(|formats| formats.iter().map(|f| f.to_string()).collect());
                assert_eq!(listed(formats), answer(windows, &format!("k32 {function} {flags:X}")), "{function} {flags:#x}");
            }
        }
        let polish = time_formats(locale_of(0x415).unwrap(), 0, false).map(|formats| formats.iter().map(|f| f.to_string()).collect());
        assert_eq!(listed(polish), answer(windows, "k32 EnumTimeFormatsA pl"));
        assert_eq!(locale_of(0x12345), None);
    }
}

#[test]
fn the_date_formats_are_windows_with_their_calendars() {
    for (_, _, windows) in both() {
        for flags in [0u32, 1, 2, 8, 3, 4, 0x10, 0x20] {
            // (The A function: the first format is not given for the second calendar again.)
            let formats = date_formats(Locale::English, flags).map(|formats| formats.iter().enumerate().filter(|(index, (f, _))| *index == 0 || *f != formats[0].0).map(|(_, (f, _))| f.to_string()).collect());
            assert_eq!(listed(formats), answer(windows, &format!("k32 EnumDateFormatsA {flags:X}")), "{flags:#x}");
        }
        for (flags, case) in [(1u32, "pl short"), (2, "pl long")] {
            let formats = date_formats(Locale::Polish, flags).map(|formats| formats.iter().map(|(f, _)| f.to_string()).collect());
            assert_eq!(listed(formats), answer(windows, &format!("k32 EnumDateFormatsA {case}")));
        }
        for (flags, lparam, case) in [(1u32, 77, "short"), (8, 78, "yearmonth")] {
            let formats = date_formats(Locale::English, flags).unwrap();
            let shown: Vec<String> = formats.iter().map(|(f, calendar)| format!("[{f}]{calendar}/{lparam}")).collect();
            assert_eq!(format!("{} = 1 error 48879", shown.join(" ")), answer(windows, &format!("k32 EnumDateFormatsExEx {case}")));
        }
    }
}

#[test]
fn an_enumeration_checks_its_callback_locale_and_flags_first() {
    for (ctx, mut m, windows) in both() {
        assert_eq!(tried(&ctx, &mut m, K32, "EnumTimeFormatsA", &[0, 0x409, 0]), answer(windows, "k32 EnumTimeFormatsA nocallback"));
        assert_eq!(tried(&ctx, &mut m, K32, "EnumTimeFormatsA", &[0x5000, 0x12345, 0]), answer(windows, "k32 EnumTimeFormatsA badlocale"));
        assert_eq!(format!("= {}", tried(&ctx, &mut m, K32, "EnumTimeFormatsA", &[0x5000, 0x409, 2])), answer(windows, "k32 EnumTimeFormatsA 2"));
        assert_eq!(format!("= {}", tried(&ctx, &mut m, K32, "EnumDateFormatsA", &[0x5000, 0x409, 3])), answer(windows, "k32 EnumDateFormatsA 3"));
        assert_eq!(tried(&ctx, &mut m, K32, "EnumDateFormatsA", &[0, 0x409, 1]), "0 error 87");
        put(&mut m, 0x1000, "xx-YY", true);
        assert_eq!(tried(&ctx, &mut m, K32, "EnumDateFormatsExEx", &[0x5000, 0x1000, 1, 0]), "0 error 87");
    }
}

#[test]
fn a_callback_gets_each_format_until_it_answers_false() {
    use crate::win32::nt6::testing::Calls;
    for (ctx, sparse, _) in both() {
        let wide = sparse.1 == 8;
        let mut memory = Calls::new(sparse);
        memory.result = 1;
        let call = |memory: &mut Calls, name: &str, args: &[u64]| -> u32 {
            let import = crate::kernel::pe::ImportName::ByName(name.into());
            if wide {
                crate::win32::x64::call(&ctx, memory, K32, &import, &crate::kernel::syscall::Args::new(args.to_vec(), true), 0).unwrap().value
            } else {
                let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
                crate::kernel::syscall::SystemCalls::call(&ctx, memory, K32, &import, &crate::kernel::syscall::Args::narrow(&narrow), 0).unwrap().value
            }
        };
        assert_eq!(call(&mut memory, "EnumTimeFormatsW", &[0x5000, 0x409, 0]), 1);
        assert_eq!(memory.calls.len(), 4, "the four formats");
        memory.calls.clear();
        memory.result = 0;
        assert_eq!(call(&mut memory, "EnumTimeFormatsA", &[0x5000, 0x409, 0]), 1);
        assert_eq!(memory.calls.len(), 1, "the callback answered FALSE");
        memory.calls.clear();
        memory.result = 1;
        assert_eq!(call(&mut memory, "EnumDateFormatsA", &[0x5000, 0x409, 1]), 1);
        assert_eq!(memory.calls.len(), 10);
        memory.calls.clear();
        assert_eq!(call(&mut memory, "EnumDateFormatsExEx", &[0x5000, 0, 8, 78]), 1);
        let extras: Vec<(u64, u64)> = memory.calls.iter().map(|(_, args)| (args[1], args[2])).collect();
        assert_eq!(extras, [(1, 78), (2, 78)], "the calendar and the lParam");
    }
}

#[test]
fn idle_cycles_are_eight_bytes_a_processor() {
    for (ctx, mut m, windows) in both() {
        let processors = crate::win32::processors::processor_count(&ctx, true);
        let per = |m: &mut Sparse| m.read_u32(OUT).unwrap() / processors;
        let _ = m.write_bytes(OUT, &0u32.to_le_bytes());
        let result = tried(&ctx, &mut m, K32, "QueryIdleProcessorCycleTime", &[OUT, 0]);
        assert_eq!(format!("{result} per processor {}", per(&mut m)), answer(windows, "k32 QueryIdleProcessorCycleTime size"));
        let _ = m.write_bytes(OUT, &4u32.to_le_bytes());
        let result = tried(&ctx, &mut m, K32, "QueryIdleProcessorCycleTime", &[OUT, OUT + 0x100]);
        assert_eq!(format!("{result} per processor {}", per(&mut m)), answer(windows, "k32 QueryIdleProcessorCycleTime small"));
        let _ = m.write_bytes(OUT, &2048u32.to_le_bytes());
        let result = tried(&ctx, &mut m, K32, "QueryIdleProcessorCycleTime", &[OUT, OUT + 0x100]);
        let counted = u8::from(m.read_bytes(OUT + 0x100, 8).unwrap() != [0; 8]);
        assert_eq!(format!("{result} per processor {} counted={counted}", per(&mut m)), answer(windows, "k32 QueryIdleProcessorCycleTime"));
        let _ = m.write_bytes(OUT, &2048u32.to_le_bytes());
        let result = tried(&ctx, &mut m, K32, "QueryIdleProcessorCycleTimeEx", &[0, OUT, OUT + 0x100]);
        assert_eq!(format!("{result} per processor {}", per(&mut m)), answer(windows, "k32 QueryIdleProcessorCycleTimeEx 0"));
        let _ = m.write_bytes(OUT, &2048u32.to_le_bytes());
        let result = tried(&ctx, &mut m, K32, "QueryIdleProcessorCycleTimeEx", &[9, OUT, OUT + 0x100]);
        assert_eq!(format!("{result} length {}", m.read_u32(OUT).unwrap()), answer(windows, "k32 QueryIdleProcessorCycleTimeEx 9"));
    }
}

#[test]
fn a_selector_entry_is_a_32_bit_programs() {
    for (ctx, mut m, windows) in both() {
        let _ = m.write_bytes(OUT, &[0x55; 8]);
        let result = tried(&ctx, &mut m, K32, "GetThreadSelectorEntry", &[-2i32 as u32, 0x23, OUT]);
        let e = m.read_bytes(OUT, 8).unwrap();
        let shown = format!("{result} limit {:04X} base {:04X} type {:X} dpl {:X} pres {:X}", u16::from_le_bytes([e[0], e[1]]), u16::from_le_bytes([e[2], e[3]]), e[5] & 0x1F, e[5] >> 5 & 3, e[5] >> 7);
        assert_eq!(shown, answer(windows, "k32 GetThreadSelectorEntry 23"));
        assert_eq!(tried(&ctx, &mut m, K32, "GetThreadSelectorEntry", &[-2i32 as u32, 0xFFF8, OUT]), answer(windows, "k32 GetThreadSelectorEntry fff8"));
        assert_eq!(tried(&ctx, &mut m, K32, "GetThreadSelectorEntry", &[0, 0x23, OUT]), answer(windows, "k32 GetThreadSelectorEntry nothread"));
    }
}

#[test]
fn what_otw_has_none_of_fails_as_windows_does_without_it() {
    for (ctx, mut m, windows) in both() {
        put(&mut m, 0x1000, "COM1", false);
        let _ = m.write_bytes(OUT, &64u32.to_le_bytes());
        assert_eq!(tried(&ctx, &mut m, K32, "GetDefaultCommConfigA", &[0x1000, OUT + 0x100, OUT]), answer(windows, "k32 GetDefaultCommConfigA COM1"));
        assert_eq!(tried(&ctx, &mut m, K32, "WaitCommEvent", &[u32::MAX, OUT, 0]), answer(windows, "k32 WaitCommEvent invalid"));
        assert_eq!(tried(&ctx, &mut m, K32, "ReadFileScatter", &[u32::MAX, OUT, 4096, 0, OUT + 0x100]), answer(windows, "k32 ReadFileScatter invalid"));
        assert_eq!(tried(&ctx, &mut m, K32, "WriteFileGather", &[u32::MAX, OUT, 4096, 0, OUT + 0x100]), answer(windows, "k32 WriteFileGather invalid"));
        assert_eq!(tried(&ctx, &mut m, K32, "SetLocaleInfoA", &[0x409, 0x1D, 0]), answer(windows, "k32 SetLocaleInfoA nodata"));
        put(&mut m, 0x1100, "x", false);
        assert_eq!(tried(&ctx, &mut m, K32, "SetLocaleInfoA", &[0x409, 0x7FFF, 0x1100]), answer(windows, "k32 SetLocaleInfoA badtype"));
        put(&mut m, 0x1100, "x", true);
        assert_eq!(tried(&ctx, &mut m, K32, "SetLocaleInfoW", &[0x409, 0x1001, 0x1100]), answer(windows, "k32 SetLocaleInfoW readonly"));
        assert_eq!(tried(&ctx, &mut m, K32, "SetLocaleInfoW", &[0x409, 0x1D, 0x1100]), "1 error 48879", "a type that can be set");
        assert_eq!(tried(&ctx, &mut m, K32, "SetUserGeoID", &[0x12345]), answer(windows, "k32 SetUserGeoID bad"));
        let _ = m.write_bytes(OUT, &[7; 16]);
        assert_eq!(tried(&ctx, &mut m, K32, "FindActCtxSectionGuid", &[0, 0, 4, OUT, OUT + 0x100]), answer(windows, "k32 FindActCtxSectionGuid"));
        assert_eq!(tried(&ctx, &mut m, K32, "FindActCtxSectionGuid", &[0, 0, 4, 0, OUT + 0x100]), answer(windows, "k32 FindActCtxSectionGuid noguid"));
        assert_eq!(tried(&ctx, &mut m, K32, "ZombifyActCtx", &[0]), answer(windows, "k32 ZombifyActCtx null"));
        assert_eq!(tried(&ctx, &mut m, K32, "ZombifyActCtx", &[u32::MAX]), answer(windows, "k32 ZombifyActCtx invalid"));
        assert_eq!(tried(&ctx, &mut m, K32, "CloseConsoleHandle", &[BAD]), answer(windows, "k32 CloseConsoleHandle bad"));
        assert_eq!(tried(&ctx, &mut m, K32, "DuplicateConsoleHandle", &[BAD, 0, 0, 2]), answer(windows, "k32 DuplicateConsoleHandle bad"));
        assert_eq!(tried(&ctx, &mut m, "ADVAPI32.dll", "ImpersonateNamedPipeClient", &[u32::MAX]), answer(windows, "k32 ImpersonateNamedPipeClient invalid"));
    }
}

#[test]
fn files_are_read_replaced_and_refused_as_windows_does() {
    let drive = crate::win32::crt::TestDir::drive("conf2260");
    for (ctx, mut m, windows) in both() {
        std::fs::write(drive.join("H.TXT"), b"0123456789").unwrap();
        put(&mut m, 0x1000, "C:\\H.TXT", false);
        let file = api(&ctx, &mut m, K32, "_lopen", &[0x1000, 0]);
        assert_ne!(file as i32, -1);
        let _ = m.write_bytes(OUT, &[b'#'; 32]);
        let read = api(&ctx, &mut m, K32, "_hread", &[file, OUT, 4]);
        assert_eq!(format!("{read} {}", String::from_utf8(m.read_bytes(OUT, 6).unwrap()).unwrap()), answer(windows, "k32 _hread 4"));
        assert_eq!(api(&ctx, &mut m, K32, "_hread", &[file, OUT, 20]).to_string(), answer(windows, "k32 _hread 20"));
        assert_eq!(api(&ctx, &mut m, K32, "_hread", &[file, OUT, 4]).to_string(), answer(windows, "k32 _hread end"));
        // A disk file is no serial port, is not unbuffered and no pipe.
        assert_eq!(tried(&ctx, &mut m, K32, "WaitCommEvent", &[file, OUT, 0]), answer(windows, "k32 WaitCommEvent file"));
        assert_eq!(tried(&ctx, &mut m, K32, "ReadFileScatter", &[file, OUT, 4096, 0, OUT + 0x100]), answer(windows, "k32 ReadFileScatter buffered"));
        assert_eq!(tried(&ctx, &mut m, K32, "WriteFileGather", &[file, OUT, 4096, 0, OUT + 0x100]), answer(windows, "k32 WriteFileGather buffered"));
        assert_eq!(tried(&ctx, &mut m, "ADVAPI32.dll", "ImpersonateNamedPipeClient", &[file]), answer(windows, "k32 ImpersonateNamedPipeClient file"));
        api(&ctx, &mut m, K32, "_lclose", &[file]);
        put(&mut m, 0x1100, "C:\\NONE1", false);
        put(&mut m, 0x1200, "C:\\NONE2", false);
        assert_eq!(tried(&ctx, &mut m, K32, "ReplaceFileA", &[0x1100, 0x1200, 0, 0, 0, 0]), value_and_error(answer(windows, "k32 ReplaceFileA absent")));
        std::fs::write(drive.join("NEW.TXT"), b"new").unwrap();
        put(&mut m, 0x1200, "C:\\NEW.TXT", false);
        assert_eq!(api(&ctx, &mut m, K32, "ReplaceFileA", &[0x1000, 0x1200, 0, 0, 0, 0]), 1);
        assert_eq!(std::fs::read(drive.join("H.TXT")).unwrap(), b"new");
        assert!(!drive.join("NEW.TXT").exists(), "{}", answer(windows, "k32 ReplaceFileA"));
        put(&mut m, 0x1300, "C:\\NONE\\", false);
        assert_eq!(tried(&ctx, &mut m, K32, "DeleteVolumeMountPointA", &[0x1300]), answer(windows, "k32 DeleteVolumeMountPointA absent"));
        std::fs::create_dir_all(drive.join("FOLDER")).unwrap();
        put(&mut m, 0x1300, "C:\\FOLDER\\", false);
        assert_eq!(tried(&ctx, &mut m, K32, "DeleteVolumeMountPointA", &[0x1300]), answer(windows, "k32 DeleteVolumeMountPointA folder"));
    }
}
