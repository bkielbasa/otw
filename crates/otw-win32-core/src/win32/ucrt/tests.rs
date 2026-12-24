//! Tests of the UCRT's calls, and the guest memories the other UCRT tests
//! share.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::read_cstr;

#[test]
fn character_classes_of_the_c_locale() {
    assert!(ascii_class("iscntrl", 0x1F) && ascii_class("iscntrl", 0x7F) && !ascii_class("iscntrl", b' ' as u32));
    assert!(ascii_class("isgraph", b'!' as u32) && !ascii_class("isgraph", b' ' as u32));
    assert!(ascii_class("ispunct", b';' as u32) && !ascii_class("ispunct", b'a' as u32) && !ascii_class("ispunct", 0x1_0000));
}

#[test]
fn getpid_is_the_process_s_id() {
    // CPython's multiprocessing compares a handle's owner with os.getpid()
    // to tell whether to duplicate it into a child (#1913).
    for pid in [0x1234, 0x2468] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().pid = pid;
        let mut m = Sparse::default();
        let outcome = call(&ctx, &mut m, "_getpid", &[]).unwrap();
        assert_eq!(outcome.wide.unwrap_or(u64::from(outcome.value)), u64::from(pid));
    }
}

#[test]
fn getenv_s_gives_the_value_and_the_size_it_needs() {
    // Qt reads its settings (QT_QPA_PLATFORM, ...) with _wgetenv_s.
    assert_eq!(getenv_s_result(None, 8, true), (0, vec![0, 0]));
    assert_eq!(getenv_s_result(Some("ab"), 8, true), (3, vec![b'a', 0, b'b', 0, 0, 0]));
    assert_eq!(getenv_s_result(Some("ab"), 3, false), (3, b"ab\0".to_vec()));
    assert_eq!(getenv_s_result(Some("abc"), 3, false), (4, vec![]), "too small: nothing written");
    assert_eq!(getenv_s_result(None, 0, false), (0, vec![]));
}

struct Flat(Vec<u8>);
impl GuestMemory for Flat {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.0.get(va as usize..va as usize + len).map(<[u8]>::to_vec)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.0.get_mut(va as usize..va as usize + bytes.len())?.copy_from_slice(bytes);
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn ptr_size(&self) -> u32 {
        8
    }
}

/// Memory anywhere, made as it is written.
#[derive(Default)]
pub(super) struct Sparse(std::collections::BTreeMap<u32, u8>);
impl GuestMemory for Sparse {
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
    fn ptr_size(&self) -> u32 {
        8
    }
}

#[test]
fn msize_and_ctime64_as_libreoffice_calls_them() {
    // #482: LibreOffice 26.8 calls both as it starts.
    let ctx = ApiContext::default();
    let mut m = Sparse::default();
    let block = ctx.shared.borrow_mut().heap.alloc(100).unwrap();
    let size = call(&ctx, &mut m, "_msize", &[block as u64]).unwrap().wide.unwrap();
    assert_eq!(size, 100, "the size asked for, as HeapSize gives (#656)");
    assert_eq!(call(&ctx, &mut m, "_msize", &[0x1234]).unwrap().wide, Some(u64::MAX), "not a block");
    assert_eq!(asctime_text(&broken_down(0)), "Thu Jan  1 00:00:00 1970\n");
    assert_eq!(asctime_text(&broken_down(1_781_000_000)), "Tue Jun  9 10:13:20 2026\n");
    m.write_bytes(0x100, &(-1i64).to_le_bytes()).unwrap();
    assert_eq!(call(&ctx, &mut m, "_ctime64", &[0x100]).unwrap().wide, Some(0), "before 1970");
    m.write_bytes(0x100, &86_400i64.to_le_bytes()).unwrap();
    let text = call(&ctx, &mut m, "_ctime64", &[0x100]).unwrap().wide.unwrap() as u32;
    assert_ne!(text, 0);
    let bytes = m.read_bytes(text, 26).unwrap();
    assert_eq!(bytes[25], 0);
    assert!(bytes.starts_with(b"Fri Jan  2 ") || bytes.starts_with(b"Thu Jan  1 ") || bytes.starts_with(b"Sat Jan  3 "), "{:?}", String::from_utf8_lossy(&bytes));
    assert!(bytes[..25].ends_with(b" 1970\n"));
}

#[test]
fn mingw_start_up_variables() {
    // MinGW's start-up writes *__p__fmode(): a real variable, kept.
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let fmode = call(&ctx, &mut memory, "__p__fmode", &[]).unwrap().wide.unwrap();
    assert_ne!(fmode, 0);
    assert_eq!(call(&ctx, &mut memory, "__p__fmode", &[]).unwrap().wide, Some(fmode));
    assert!(arg_count("_fpreset").is_some());
    assert!(call(&ctx, &mut memory, "_fpreset", &[]).is_some());
}

#[test]
fn swab_swaps_each_pair_of_bytes() {
    // VLC's ES demuxer (libes_plugin) imports it from msvcrt (#158).
    let ctx = ApiContext::default();
    let mut m = Sparse::default();
    m.write_bytes(0x100, b"abcdefg").unwrap();
    assert_eq!(arg_count("_swab"), Some(3));
    call(&ctx, &mut m, "_swab", &[0x100, 0x200, 7]).unwrap();
    assert_eq!(m.read_bytes(0x200, 7).unwrap(), b"badcfe\0", "an odd last byte is left out");
    assert!(call(&ctx, &mut m, "_swab", &[0x100, 0x300, (-4i32) as u32 as u64]).is_some(), "a negative count swaps nothing");
    assert_eq!(m.read_bytes(0x300, 2).unwrap(), [0, 0]);
}

#[test]
fn the_secure_string_functions_the_dotnet_runtime_uses() {
    let ctx = ApiContext::default();
    let mut m = Sparse::default();
    let wide = |text: &str| text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
    let read_wide = |m: &mut Sparse, va: u32| String::from_utf16_lossy(&crate::win32::unicode::read_wstr(m, va));
    // strtok_s: tokens in turn, the place kept in the context.
    m.write_bytes(0x100, b"a,,bc;d\0").unwrap();
    m.write_bytes(0x200, b",;\0").unwrap();
    let mut tokens = Vec::new();
    let mut text = 0x100u64;
    while let Some(token) = call(&ctx, &mut m, "strtok_s", &[text, 0x200, 0x300]).and_then(|o| o.wide).filter(|&t| t != 0) {
        tokens.push(String::from_utf8_lossy(&crate::win32::read_cstr(&mut m, token as u32)).into_owned());
        text = 0;
    }
    assert_eq!(tokens, ["a", "bc", "d"]);
    // wcsncat_s: appended up to the count, or ERANGE when it would not fit.
    m.write_bytes(0x400, &wide("ab")).unwrap();
    m.write_bytes(0x500, &wide("cdef")).unwrap();
    assert_eq!(call(&ctx, &mut m, "wcsncat_s", &[0x400, 8, 0x500, 2]).unwrap().wide, Some(0));
    assert_eq!(read_wide(&mut m, 0x400), "abcd");
    assert_eq!(call(&ctx, &mut m, "wcsncat_s", &[0x400, 6, 0x500, 4]).unwrap().wide, Some(ERANGE as u64));
    // _itow_s and _ultow_s: a sign only in base 10.
    assert_eq!(call(&ctx, &mut m, "_itow_s", &[(-42i32) as u32 as u64, 0x600, 16, 10]).unwrap().wide, Some(0));
    assert_eq!(read_wide(&mut m, 0x600), "-42");
    call(&ctx, &mut m, "_itow_s", &[(-1i32) as u32 as u64, 0x600, 16, 16]);
    assert_eq!(read_wide(&mut m, 0x600), "ffffffff");
    call(&ctx, &mut m, "_ultow_s", &[0xFFFF_FFFF, 0x600, 16, 10]);
    assert_eq!(read_wide(&mut m, 0x600), "4294967295");
    // Wide character classes and _wcserror_s.
    assert_eq!(call(&ctx, &mut m, "iswupper", &[b'Q' as u64]).unwrap().wide, Some(1));
    assert_eq!(call(&ctx, &mut m, "iswupper", &[b'q' as u64]).unwrap().wide, Some(0));
    assert_eq!(call(&ctx, &mut m, "iswascii", &[0xE9]).unwrap().wide, Some(0));
    assert_eq!(call(&ctx, &mut m, "_wcserror_s", &[0x700, 64, 2]).unwrap().wide, Some(0));
    assert!(!read_wide(&mut m, 0x700).is_empty());
    assert!(arg_count("_invoke_watson").is_some() && arg_count("_copysign").is_some() && arg_count("_isnanf").is_some());
}

#[test]
fn memory_functions() {
    let ctx = ApiContext::default();
    let mut m = Sparse::default();
    let _ = m.write_bytes(0x1000, b"hello world");
    assert_eq!(call(&ctx, &mut m, "memcpy", &[0x2000, 0x1000, 5]).unwrap().wide, Some(0x2000));
    assert_eq!(m.read_bytes(0x2000, 5).unwrap(), b"hello");
    call(&ctx, &mut m, "memset", &[0x2000, b'x' as u64, 2]);
    assert_eq!(m.read_bytes(0x2000, 5).unwrap(), b"xxllo");
    assert_eq!(call(&ctx, &mut m, "memchr", &[0x1000, b'w' as u64, 11]).unwrap().wide, Some(0x1006));
    assert_eq!(call(&ctx, &mut m, "memchr", &[0x1000, b'z' as u64, 11]).unwrap().wide, Some(0));
    assert_eq!(call(&ctx, &mut m, "memcmp", &[0x1000, 0x2000, 5]).unwrap().wide.map(|v| v as i64), Some(i64::from(b'h') - i64::from(b'x')));
    assert_eq!(call(&ctx, &mut m, "memcmp", &[0x1002, 0x2002, 3]).unwrap().wide, Some(0));
}

#[test]
fn searching_strings() {
    // MinGW's UCRT programs import these from api-ms-win-crt-private
    // and -string: a missing one returned 0, so "a/b" had no '/'.
    let ctx = ApiContext::default();
    let mut m = Sparse::default();
    let _ = m.write_bytes(0x1000, b"http:host:80/x\0");
    let find = |m: &mut Sparse, name: &str, a: u64, b: u64| call(&ctx, m, name, &[a, b]).unwrap().wide;
    assert_eq!(find(&mut m, "strchr", 0x1000, b':' as u64), Some(0x1004));
    assert_eq!(find(&mut m, "strrchr", 0x1000, b':' as u64), Some(0x1009));
    assert_eq!(find(&mut m, "strchr", 0x1000, b'@' as u64), Some(0));
    assert_eq!(find(&mut m, "strchr", 0x1000, 0), Some(0x100E));
    // Only the low byte of the int counts.
    assert_eq!(find(&mut m, "strchr", 0x1000, 0x100 | b'/' as u64), Some(0x100C));
    let wide: Vec<u8> = "a\\b\\c\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let _ = m.write_bytes(0x2000, &wide);
    assert_eq!(find(&mut m, "wcschr", 0x2000, b'\\' as u64), Some(0x2002));
    assert_eq!(find(&mut m, "wcsrchr", 0x2000, b'\\' as u64), Some(0x2006));
    let _ = m.write_bytes(0x3000, b"host:80\0");
    assert_eq!(find(&mut m, "strstr", 0x1000, 0x3000), Some(0x1005));
    let _ = m.write_bytes(0x3100, b"nope\0");
    assert_eq!(find(&mut m, "strstr", 0x1000, 0x3100), Some(0));
}

#[test]
fn printf_reads_a_64_bit_va_list() {
    let mut memory = Flat(vec![0; 512]);
    memory.write_bytes(100, b"Parent\0").unwrap();
    memory.write_bytes(120, b"hello\0").unwrap();
    // va_list: "Parent", 1 (long), "hello"
    memory.write_bytes(200, &100u64.to_le_bytes()).unwrap();
    memory.write_bytes(208, &1u64.to_le_bytes()).unwrap();
    memory.write_bytes(216, &120u64.to_le_bytes()).unwrap();
    let fmt: Vec<u16> = "[%s %ld]: %s|%5.2f".encode_utf16().collect();
    memory.write_bytes(224, &2.5f64.to_bits().to_le_bytes()).unwrap();
    let out = format(&mut memory, &fmt, 200, false, false, locale::Ctype::C).unwrap();
    assert_eq!(String::from_utf16_lossy(&out), "[Parent 1]: hello| 2.50");
}

#[test]
fn a_width_or_precision_of_gigabytes_makes_no_text_that_long() {
    // printf("%*d", 0x7FFFFFFF, 1), "%.*f", and 30 digits of width in
    // the format (#348): a million characters at most, no overflow.
    let mut memory = Flat(vec![0; 512]);
    memory.write_bytes(200, &0x7FFF_FFFFu64.to_le_bytes()).unwrap();
    memory.write_bytes(208, &1u64.to_le_bytes()).unwrap();
    let fmt: Vec<u16> = "%*d".encode_utf16().collect();
    assert_eq!(format(&mut memory, &fmt, 200, false, false, locale::Ctype::C).unwrap().len(), PRINTF_LARGEST);
    memory.write_bytes(208, &1.5f64.to_bits().to_le_bytes()).unwrap();
    let fmt: Vec<u16> = "%.*f".encode_utf16().collect();
    assert_eq!(format(&mut memory, &fmt, 200, false, false, locale::Ctype::C).unwrap().len(), 2 + FLOAT_PRECISION_LARGEST);
    let fmt: Vec<u16> = "%.*d".encode_utf16().collect();
    assert_eq!(format(&mut memory, &fmt, 200, false, false, locale::Ctype::C).unwrap().len(), PRINTF_LARGEST);
    let fmt: Vec<u16> = "%999999999999999999999999999999d".encode_utf16().collect();
    assert_eq!(format(&mut memory, &fmt, 208, false, false, locale::Ctype::C).unwrap().len(), PRINTF_LARGEST);
    // An ordinary width as it was.
    let fmt: Vec<u16> = "%5d".encode_utf16().collect();
    memory.write_bytes(208, &42u64.to_le_bytes()).unwrap();
    assert_eq!(String::from_utf16_lossy(&format(&mut memory, &fmt, 208, false, false, locale::Ctype::C).unwrap()), "   42");
}

#[test]
fn floats_format_like_the_c_library() {
    assert_eq!(format_float(1.5, b'f', Some(2), false), "1.50");
    assert_eq!(format_float(12345.678, b'e', None, false), "1.234568e+04");
    assert_eq!(format_float(0.0001, b'g', None, false), "0.0001");
    assert_eq!(format_float(1e-5, b'g', None, false), "1e-05");
    assert_eq!(format_float(100.0, b'g', None, false), "100");
    assert_eq!(format_float(f64::INFINITY, b'f', None, false), "inf");
}

#[test]
fn numbers_parse_like_strtol_and_strtod() {
    let units = |s: &str| s.encode_utf16().collect::<Vec<_>>();
    assert_eq!(parse_integer(&units("  -42xyz"), 10), (42, true, 5, false));
    assert_eq!(parse_integer(&units("0x1F"), 0), (31, false, 4, false));
    assert_eq!(parse_integer(&units("017"), 0), (15, false, 3, false));
    assert_eq!(parse_float(&units(" 3.25e2!")), (325.0, 7));
    assert_eq!(parse_float(&units("abc")).1, 0);
}

#[test]
fn dates_convert_both_ways() {
    let tm = broken_down(951_782_400); // 2000-02-29 00:00:00
    assert_eq!(&tm[..8], &[0, 0, 0, 29, 1, 100, 2, 59]);
    assert_eq!(time_of(&tm), 951_782_400);
}

#[test]
fn the_whole_command_line_is_there_for_mingws_winmain_start_up() {
    // llvm-mingw's WinMain start-up (UCRT) reads __p__acmdln to find
    // what follows the program's name: without it a GUI program read
    // a null pointer before WinMain (DROPTGT.EXE, #680).
    #[derive(Default)]
    struct Mem(std::collections::BTreeMap<u32, u8>);
    impl GuestMemory for Mem {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            Some((0..len as u32).map(|i| self.0.get(&(va + i)).copied().unwrap_or(0)).collect())
        }
        fn write_bytes(&mut self, va: u32, data: &[u8]) -> Option<()> {
            for (i, &b) in data.iter().enumerate() {
                self.0.insert(va + i as u32, b);
            }
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
    }
    let mut ctx = ApiContext::default();
    ctx.shared.borrow().heap.add_range(0x10_0000, 0x1_0000);
    let mut memory = Mem::default();
    memory.write_bytes(0x2000, b"\"C:\\DROPTGT.EXE\" 10 20\0").unwrap();
    ctx.command_line_va = 0x2000;
    assert!(arg_count("__p__acmdln").is_some() && arg_count("__p__wcmdln").is_some());
    let slot = call(&ctx, &mut memory, "__p__acmdln", &[]).unwrap().value as u32;
    let text = memory.read_u32(slot).unwrap();
    assert_eq!(read_cstr(&mut memory, text), b"\"C:\\DROPTGT.EXE\" 10 20");
    let slot = call(&ctx, &mut memory, "__p__wcmdln", &[]).unwrap().value as u32;
    let text = memory.read_u32(slot).unwrap();
    assert_eq!(memory.read_bytes(text, 4).unwrap(), b"\"\0C\0");
    // _pgmptr and _wpgmptr through their functions: the program's whole
    // path (Git for Windows' git.exe reads __p__wpgmptr's, #1865).
    ctx.shared.borrow_mut().program_path = b"C:\\Git\\cmd\\git.exe".to_vec();
    let slot = call(&ctx, &mut memory, "__p__pgmptr", &[]).unwrap().value as u32;
    let text = memory.read_u32(slot).unwrap();
    assert_eq!(read_cstr(&mut memory, text), b"C:\\Git\\cmd\\git.exe");
    let slot = call(&ctx, &mut memory, "__p__wpgmptr", &[]).unwrap().value as u32;
    let text = memory.read_u32(slot).unwrap();
    assert_ne!(text, 0);
    assert_eq!(memory.read_bytes(text, 6).unwrap(), b"C\0:\0\\\0");
}

/// wcscat, wcsncat, wcsspn and wcscspn as their narrow forms do, on
/// UTF-16 (Git for Windows' git.exe launcher builds its command line with
/// them, #1865: stubbed, it lost its arguments).
#[test]
fn the_wide_string_functions_join_and_span() {
    let ctx = ApiContext::default();
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    let wide = |s: &str| s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
    let read = |memory: &mut crate::win32::nt6::testing::Sparse, va: u32| String::from_utf16_lossy(&crate::win32::unicode::read_wstr(memory, va));
    memory.write_bytes(0x1000, &wide("git.exe")).unwrap();
    memory.write_bytes(0x2000, &wide(" --version")).unwrap();
    assert_eq!(call(&ctx, &mut memory, "wcscat", &[0x1000, 0x2000]).unwrap().value, 0x1000);
    assert_eq!(read(&mut memory, 0x1000), "git.exe --version");
    assert_eq!(call(&ctx, &mut memory, "wcsncat", &[0x1000, 0x2000, 3]).unwrap().value, 0x1000);
    assert_eq!(read(&mut memory, 0x1000), "git.exe --version --");
    memory.write_bytes(0x3000, &wide(" -")).unwrap();
    assert_eq!(call(&ctx, &mut memory, "wcsspn", &[0x2000, 0x3000]).unwrap().value, 3);
    memory.write_bytes(0x3000, &wide("si")).unwrap();
    assert_eq!(call(&ctx, &mut memory, "wcscspn", &[0x2000, 0x3000]).unwrap().value, 6);
}

#[test]
fn command_lines_split_like_the_c_library() {
    let units = |s: &str| s.encode_utf16().collect::<Vec<_>>();
    let args = split_command_line(&units(r#"prog.exe "a b" c\"d e\\"#));
    let text: Vec<String> = args.iter().map(|a| String::from_utf16_lossy(a)).collect();
    assert_eq!(text, ["prog.exe", "a b", "c\"d", "e\\\\"]);
}

#[test]
fn arm64_mixed_float_and_int_ucrt_calls_use_x0_after_d0() {
    struct Arm64Mem {
        mem: std::collections::BTreeMap<u32, u8>,
        d0: u64,
        out_d0: u64,
    }
    impl GuestMemory for Arm64Mem {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            Some((0..len as u32).map(|i| self.mem.get(&(va + i)).copied().unwrap_or(0)).collect())
        }
        fn write_bytes(&mut self, va: u32, data: &[u8]) -> Option<()> {
            for (i, &b) in data.iter().enumerate() {
                self.mem.insert(va + i as u32, b);
            }
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
        fn ptr_size(&self) -> u32 { 8 }
        fn is_arm64(&self) -> bool { true }
        fn xmm(&mut self, index: usize) -> u64 { if index == 0 { self.d0 } else { 0 } }
        fn set_xmm0(&mut self, bits: u64) { self.out_d0 = bits; }
    }

    let ctx = ApiContext::default();
    let mut m = Arm64Mem { mem: Default::default(), d0: 3.0f64.to_bits(), out_d0: 0 };
    // ldexp(3.0, 4): 3.0 in D0, 4 in X0 (a[0]).
    call(&ctx, &mut m, "ldexp", &[4, 99]).unwrap();
    assert_eq!(f64::from_bits(m.out_d0), 48.0);

    // frexp(6.0, &exp): 6.0 in D0, &exp in X0 (a[0]).
    m.d0 = 6.0f64.to_bits();
    call(&ctx, &mut m, "frexp", &[0x200, 0]).unwrap();
    assert_eq!(f64::from_bits(m.out_d0), 0.75);
    assert_eq!(m.read_u32(0x200), Some(3));
}

#[test]
fn a_file_grown_past_what_otw_can_give_is_a_full_disk() {
    // #352: the bare-metal file system's set_len and write refuse a
    // size the kernel's heap cannot give with OutOfMemory.
    assert_eq!(win32_error_of(&std::io::Error::from(std::io::ErrorKind::OutOfMemory)), 112);
}

#[test]
fn win32_errors_map_to_errno_as_dosmaperr_does() {
    // #160: a failed open is ENOENT, not "No error".
    for (error, errno) in [
        (2, ENOENT),   // ERROR_FILE_NOT_FOUND
        (3, ENOENT),   // ERROR_PATH_NOT_FOUND
        (15, ENOENT),  // ERROR_INVALID_DRIVE
        (18, ENOENT),  // ERROR_NO_MORE_FILES
        (123, EINVAL), // ERROR_INVALID_NAME: not in the table
        (206, ENOENT), // ERROR_FILENAME_EXCED_RANGE
        (4, 24),       // ERROR_TOO_MANY_OPEN_FILES: EMFILE
        (5, EACCES),   // ERROR_ACCESS_DENIED
        (32, EACCES),  // ERROR_SHARING_VIOLATION (19..=36)
        (33, EACCES),  // ERROR_LOCK_VIOLATION
        (6, EBADF),    // ERROR_INVALID_HANDLE
        (8, 12),       // ERROR_NOT_ENOUGH_MEMORY: ENOMEM
        (11, 8),       // ERROR_BAD_FORMAT: ENOEXEC
        (193, 8),      // ERROR_BAD_EXE_FORMAT (188..=202): ENOEXEC
        (17, 18),      // ERROR_NOT_SAME_DEVICE: EXDEV
        (80, 17),      // ERROR_FILE_EXISTS: EEXIST
        (183, 17),     // ERROR_ALREADY_EXISTS: EEXIST
        (87, EINVAL),  // ERROR_INVALID_PARAMETER
        (109, 32),     // ERROR_BROKEN_PIPE: EPIPE
        (112, 28),     // ERROR_DISK_FULL: ENOSPC
        (128, 10),     // ERROR_WAIT_NO_CHILDREN: ECHILD
        (145, 41),     // ERROR_DIR_NOT_EMPTY: ENOTEMPTY
        (0, EINVAL),
    ] {
        assert_eq!(dosmaperr(error), errno, "Win32 error {error}");
    }
}

/// Memory whose running thread can be changed.
#[derive(Default)]
pub(super) struct Threads {
    pub(super) memory: Sparse,
    pub(super) thread: u32,
}
impl GuestMemory for Threads {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn current_thread(&self) -> u32 {
        self.thread
    }
}

pub(super) fn errno_of(ctx: &ApiContext, m: &mut dyn GuestMemory) -> (u32, u32) {
    let errno = call(ctx, m, "_errno", &[]).unwrap().wide.unwrap() as u32;
    let doserrno = call(ctx, m, "__doserrno", &[]).unwrap().wide.unwrap() as u32;
    (m.read_u32(errno).unwrap(), m.read_u32(doserrno).unwrap())
}

#[test]
fn errno_is_each_threads_own() {
    let ctx = ApiContext::default();
    let mut m = Threads { thread: 1, ..Threads::default() };
    let first = call(&ctx, &mut m, "_errno", &[]).unwrap().wide.unwrap();
    call(&ctx, &mut m, "_set_errno", &[ERANGE as u64]).unwrap();
    m.thread = 2;
    let second = call(&ctx, &mut m, "_errno", &[]).unwrap().wide.unwrap();
    assert_ne!(first, second, "each thread has its own");
    assert_eq!(errno_of(&ctx, &mut m), (0, 0), "a new thread starts with 0");
    call(&ctx, &mut m, "_set_errno", &[EACCES as u64]).unwrap();
    m.thread = 1;
    assert_eq!(errno_of(&ctx, &mut m).0, ERANGE, "the other thread's did not change it");
    assert_eq!(call(&ctx, &mut m, "_errno", &[]).unwrap().wide, Some(first), "the same place each time");
    // _doserrno sits next to it, per thread too.
    assert_eq!(call(&ctx, &mut m, "__doserrno", &[]).unwrap().wide, Some(first + 4));
    // A thread that ended gives its up.
    thread_exited(&ctx, 2);
    assert_eq!(ctx.shared.borrow().heap.errno_of(2), None);
}

/// A process on its own drive C: (empty but for `EXISTS.TXT` and the
/// folder `DIR`).
pub(super) fn on_drive(name: &str) -> (ApiContext, Sparse) {
    let root = crate::win32::crt::TestDir::drive(&format!("ucrt-errno-{name}")).kept();
    std::fs::create_dir_all(root.join("DIR")).unwrap();
    std::fs::write(root.join("EXISTS.TXT"), b"x").unwrap();
    (ApiContext::default(), Sparse::default())
}
