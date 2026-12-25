//! Round 21 of #2028 (#2247): the C runtime's out pointers, buffers,
//! `va_list`s and structures above 4 GiB are used whole, where the calls
//! before wrote or read at their low halves; and a FILE, a locale or a
//! search handle above 4 GiB is none of OTW's, whatever is at its low
//! half. Each scenario runs three times: below 4 GiB, in the 64-bit
//! MSYS2 runtime's heap at 0x8_0000_0000 (its low half is 0: nothing may
//! be written in the low 64 KiB), and at an address whose low half is
//! memory of the program's own (the decoy, which must survive). The
//! three give the same.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::nt6::testing::High;

/// The MSYS2 runtime's heap: its low half is 0.
const HEAP: u64 = 0x8_0000_0000;
/// Above 4 GiB, its low half the decoy's.
const ALIAS: u64 = 0x1_0020_0000;
const LOW: u64 = 0x0040_0000;
const DECOY_BYTES: usize = 0x3000;

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, High::new())
}

fn run(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = call(ctx, m, name, args).unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn put(m: &mut High, at: u64, text: &[u8]) -> u64 {
    let mut bytes = text.to_vec();
    bytes.push(0);
    let _ = m.write_bytes_at(at, &bytes);
    at
}

fn put_wide(m: &mut High, at: u64, text: &str) -> u64 {
    let units: Vec<u16> = text.encode_utf16().collect();
    unicode::write_wide_at(m, at, &units, true);
    at
}

fn pointers(m: &mut High, at: u64, values: &[u64]) -> u64 {
    for (index, value) in values.iter().enumerate() {
        let _ = m.write_u64_at(at + 8 * index as u64, *value);
    }
    at
}

fn wide_text(m: &mut High, at: u64) -> String {
    String::from_utf16_lossy(&wstr(m, at))
}

fn nothing_low(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// `scenario` at each base: the same results, nothing in the low 64 KiB
/// for the heap whose low half is 0, the decoy at ALIAS's low half kept.
fn at_each_base<R: PartialEq + core::fmt::Debug>(scenario: impl Fn(&ApiContext, &mut High, u64) -> R) {
    let low = {
        let (ctx, mut m) = x64();
        scenario(&ctx, &mut m, LOW)
    };
    let (ctx, mut m) = x64();
    assert_eq!(scenario(&ctx, &mut m, HEAP), low, "in the heap at 0x8_0000_0000");
    nothing_low(&m);
    let (ctx, mut m) = x64();
    let decoy = vec![0xDDu8; DECOY_BYTES];
    let _ = m.write_bytes_at(ALIAS & 0xFFFF_FFFF, &decoy);
    assert_eq!(scenario(&ctx, &mut m, ALIAS), low, "above the decoy");
    assert_eq!(m.read_bytes_at(ALIAS & 0xFFFF_FFFF, DECOY_BYTES).unwrap(), decoy, "the decoy at the low half");
}

/// strtol's and its family's `*endptr`, the `_itoa` family's buffers,
/// frexp's and modf's outs.
#[test]
fn the_number_calls_write_their_outs_whole() {
    at_each_base(|ctx, m, base| {
        let mut got = Vec::new();
        let text = put(m, base + 0x100, b"  -123abc");
        let wide = put_wide(m, base + 0x180, "ff zz");
        for (name, string, radix) in [
            ("strtol", text, 10),
            ("strtoul", text, 10),
            ("strtoll", text, 10),
            ("strtoull", text, 10),
            ("_strtoui64", text, 10),
            ("wcstol", wide, 16),
            ("wcstoul", wide, 16),
            ("wcstoll", wide, 16),
            ("wcstoull", wide, 16),
            ("_wcstoui64", wide, 16),
        ] {
            let _ = m.write_u64_at(base + 0x200, 0xEEEE_EEEE_EEEE_EEEE);
            got.push(run(ctx, m, name, &[string, base + 0x200, radix]));
            got.push(m.read_u64_at(base + 0x200).unwrap() - base);
        }
        run(ctx, m, "_i64toa", &[(-42i64) as u64, base + 0x300, 10]);
        got.extend(cstr(m, base + 0x300).iter().map(|&b| u64::from(b)));
        run(ctx, m, "_ui64toa", &[u64::MAX, base + 0x300, 16]);
        got.extend(cstr(m, base + 0x300).iter().map(|&b| u64::from(b)));
        got.push(run(ctx, m, "_itoa_s", &[255, base + 0x340, 16, 16]));
        got.extend(cstr(m, base + 0x340).iter().map(|&b| u64::from(b)));
        got.push(run(ctx, m, "_ltoa_s", &[(-7i32) as u32 as u64, base + 0x340, 16, 10]));
        got.extend(cstr(m, base + 0x340).iter().map(|&b| u64::from(b)));
        for name in ["_itow_s", "_ltow_s", "_ultow_s", "_i64tow_s", "_ui64tow_s"] {
            got.push(run(ctx, m, name, &[1234, base + 0x380, 16, 10]));
            got.extend(wstr(m, base + 0x380).iter().map(|&u| u64::from(u)));
        }
        // (The double is register XMM0's: 0 here.)
        for name in ["frexp", "modf", "modff"] {
            let _ = m.write_u64_at(base + 0x400, 0xEEEE_EEEE_EEEE_EEEE);
            run(ctx, m, name, &[0, base + 0x400]);
            let out = m.read_u64_at(base + 0x400).unwrap();
            assert_ne!(out, 0xEEEE_EEEE_EEEE_EEEE, "{name} wrote its out");
            got.push(out);
        }
        got
    });
}

/// The printf and scanf families' buffer, `va_list` and what the list
/// points at (`%s`, `%n`, scanf's places).
#[test]
fn printf_and_scanf_take_their_buffer_and_list_whole() {
    at_each_base(|ctx, m, base| {
        let mut got = Vec::new();
        let word = put(m, base + 0x100, b"seven");
        let fmt = put(m, base + 0x140, b"%d %s%n!");
        let list = pointers(m, base + 0x180, &[7, word, base + 0x1C0]);
        let _ = m.write_u32_at(base + 0x1C0, 0xEEEE_EEEE);
        got.push(run(ctx, m, "__stdio_common_vsprintf", &[0, base + 0x200, 64, fmt, 0, list]));
        got.extend(cstr(m, base + 0x200).iter().map(|&b| u64::from(b)));
        got.push(u64::from(m.read_u32_at(base + 0x1C0).unwrap()));
        // The numbered form: `%2$s %1$d`.
        let fmt = put(m, base + 0x240, b"%2$s %1$d");
        got.push(run(ctx, m, "__stdio_common_vsprintf_p", &[0, base + 0x280, 64, fmt, 0, list]));
        got.extend(cstr(m, base + 0x280).iter().map(|&b| u64::from(b)));
        // The wide form.
        let wfmt = put_wide(m, base + 0x300, "%d|%hs");
        got.push(run(ctx, m, "__stdio_common_vswprintf", &[0, base + 0x380, 32, wfmt, 0, list]));
        got.extend(wstr(m, base + 0x380).iter().map(|&u| u64::from(u)));
        // The secure and the counted forms.
        let fmt = put(m, base + 0x140, b"%d %s");
        got.push(run(ctx, m, "__stdio_common_vsprintf_s", &[0, base + 0x400, 64, fmt, 0, list]));
        got.extend(cstr(m, base + 0x400).iter().map(|&b| u64::from(b)));
        got.push(run(ctx, m, "__stdio_common_vsnprintf_s", &[0, base + 0x440, 64, 3, fmt, 0, list]));
        got.extend(cstr(m, base + 0x440).iter().map(|&b| u64::from(b)));

        // sscanf("12 abc 3.5 x", "%d %s %lf %c%n", &i, s, &d, &c, &n)
        let input = put(m, base + 0x500, b"12 abc 3.5 x");
        let fmt = put(m, base + 0x540, b"%d %s %lf %c%n");
        let places = [base + 0x600, base + 0x620, base + 0x640, base + 0x660, base + 0x680];
        for place in places {
            let _ = m.write_u64_at(place, 0xEEEE_EEEE_EEEE_EEEE);
        }
        let list = pointers(m, base + 0x580, &places);
        got.push(run(ctx, m, "__stdio_common_vsscanf", &[0, input, u64::MAX, fmt, 0, list]));
        got.push(u64::from(m.read_u32_at(places[0]).unwrap()));
        got.extend(cstr(m, places[1]).iter().map(|&b| u64::from(b)));
        got.push(m.read_u64_at(places[2]).unwrap());
        got.push(u64::from(m.read_bytes_at(places[3], 1).unwrap()[0]));
        got.push(u64::from(m.read_u32_at(places[4]).unwrap()));
        let winput = put_wide(m, base + 0x700, "41 wide");
        let wfmt = put_wide(m, base + 0x740, "%d %s");
        let list = pointers(m, base + 0x580, &[base + 0x600, base + 0x7C0]);
        got.push(run(ctx, m, "__stdio_common_vswscanf", &[0, winput, u64::MAX, wfmt, 0, list]));
        got.push(u64::from(m.read_u32_at(base + 0x600).unwrap()));
        got.extend(wstr(m, base + 0x7C0).iter().map(|&u| u64::from(u)));
        got
    });
}

/// The path calls' buffers, the stat and find structures, `_sopen_s`'s
/// descriptor, `fgets`, `fgetws`, `fprintf`'s and `fscanf`'s lists, the
/// stream's buffer pointers and `_futime`'s times.
#[test]
fn the_file_calls_use_their_buffers_and_structures_whole() {
    at_each_base(|ctx, m, base| {
        let _drive = crate::win32::crt::TestDir::drive("ucrt-high2247");
        let mut got = Vec::new();
        let path = put(m, base + 0x100, b"C:\\ROUND21.TXT");
        let mode = put(m, base + 0x140, b"w+b");
        let stream = run(ctx, m, "fopen", &[path, mode]);
        assert_ne!(stream, 0, "fopen");
        // fprintf(stream, "%s %d\n", "line", 5), then fgets and fscanf.
        let word = put(m, base + 0x180, b"line");
        let fmt = put(m, base + 0x1A0, b"%s %d\n");
        let list = pointers(m, base + 0x1C0, &[word, 5]);
        got.push(run(ctx, m, "__stdio_common_vfprintf", &[0, stream, fmt, 0, list]));
        got.push(run(ctx, m, "__stdio_common_vfprintf", &[0, stream, fmt, 0, list]));
        assert_eq!(run(ctx, m, "fseek", &[stream, 0, 0]), 0);
        assert_eq!(run(ctx, m, "fgets", &[base + 0x200, 32, stream]), base + 0x200);
        got.extend(cstr(m, base + 0x200).iter().map(|&b| u64::from(b)));
        let fmt = put(m, base + 0x240, b"%s %d");
        let list = pointers(m, base + 0x260, &[base + 0x280, base + 0x2C0]);
        got.push(run(ctx, m, "__stdio_common_vfscanf", &[0, stream, fmt, 0, list]));
        got.extend(cstr(m, base + 0x280).iter().map(|&b| u64::from(b)));
        got.push(u64::from(m.read_u32_at(base + 0x2C0).unwrap()));
        assert_eq!(run(ctx, m, "fseek", &[stream, 0, 0]), 0);
        assert_eq!(run(ctx, m, "fgetws", &[base + 0x300, 32, stream]), base + 0x300);
        got.extend(wstr(m, base + 0x300).iter().map(|&u| u64::from(u)));
        // _get_stream_buffer_pointers(stream, &base, &ptr, &count)
        assert_eq!(run(ctx, m, "_get_stream_buffer_pointers", &[stream, base + 0x380, base + 0x388, base + 0x390]), 0);
        for at in [0x380, 0x388, 0x390] {
            got.push(m.read_u64_at(base + at).unwrap() - stream);
        }
        assert_eq!(run(ctx, m, "fclose", &[stream]), 0);

        // _sopen_s(&fd, path, _O_BINARY | _O_RDWR, _SH_DENYNO, 0)
        let _ = m.write_u32_at(base + 0x400, 0xEEEE_EEEE);
        got.push(run(ctx, m, "_sopen_s", &[base + 0x400, path, 0x8002, 0x40, 0]));
        let fd = u64::from(m.read_u32_at(base + 0x400).unwrap());
        assert!(fd < 0x1000, "_sopen_s's descriptor: {fd:x}");
        // (None there: -1 in the out.)
        let missing = put(m, base + 0x420, b"C:\\NONE21.TXT");
        let _ = m.write_u32_at(base + 0x440, 0xEEEE_EEEE);
        got.push(run(ctx, m, "_sopen_s", &[base + 0x440, missing, 0x8002, 0x40, 0]));
        got.push(u64::from(m.read_u32_at(base + 0x440).unwrap()));
        // _futime64(fd, &times), _fstat64(fd, &st), _stat64(path, &st)
        let _ = m.write_u64_at(base + 0x480, 1_000_000_000);
        let _ = m.write_u64_at(base + 0x488, 1_100_000_000);
        got.push(run(ctx, m, "_futime64", &[fd, base + 0x480]));
        got.push(run(ctx, m, "_fstat64", &[fd, base + 0x500]));
        got.push(run(ctx, m, "_stat64", &[path, base + 0x580]));
        for st in [0x500, 0x580] {
            // st_mode and st_size (the times are the clock's).
            got.push(u64::from(m.read_u32_at(base + st + 4).unwrap()));
            got.push(m.read_u64_at(base + st + 24).unwrap());
            assert_ne!(m.read_u32_at(base + st + 4), Some(0), "the structure was filled");
        }
        let _ = run(ctx, m, "_close", &[fd]);

        // _findfirst64(pattern, &data), _findnext64, _findclose.
        let pattern = put(m, base + 0x600, b"C:\\ROUND21.*");
        let search = run(ctx, m, "_findfirst64", &[pattern, base + 0x800]);
        assert!(search != u64::MAX && search < 1 << 32, "_findfirst64: {search:x}");
        // (The name, after the attributes, three times and the size.)
        got.extend(cstr(m, base + 0x800 + 40).iter().map(|&b| u64::from(b)));
        got.push(run(ctx, m, "_findnext64", &[search, base + 0x800]));
        // A handle above 4 GiB is no search; the one at its low half goes on.
        got.push(run(ctx, m, "_findnext64", &[(1 << 32) | search, base + 0x800]));
        got.push(run(ctx, m, "_findclose", &[(1 << 32) | search]));
        assert_eq!(run(ctx, m, "_findclose", &[search]), 0, "the search was still open");

        // _splitpath_s, _makepath_s, _fullpath, _wgetcwd, _chdir, _mktemp_s.
        let full = put(m, base + 0x900, b"C:\\dir\\name.ext");
        got.push(run(ctx, m, "_splitpath_s", &[full, base + 0x940, 8, base + 0x950, 32, base + 0x980, 32, base + 0x9C0, 16]));
        for part in [0x940, 0x950, 0x980, 0x9C0] {
            got.extend(cstr(m, base + part).iter().map(|&b| u64::from(b)));
            got.push(0);
        }
        got.push(run(ctx, m, "_makepath_s", &[base + 0xA00, 64, base + 0x940, base + 0x950, base + 0x980, base + 0x9C0]));
        got.extend(cstr(m, base + 0xA00).iter().map(|&b| u64::from(b)));
        let relative = put(m, base + 0xA80, b"C:\\dir\\..\\other.txt");
        assert_eq!(run(ctx, m, "_fullpath", &[base + 0xB00, relative, 260]), base + 0xB00, "the program's buffer comes back");
        got.extend(cstr(m, base + 0xB00).iter().map(|&b| u64::from(b)));
        assert_eq!(run(ctx, m, "_wgetcwd", &[base + 0xC00, 260]), base + 0xC00, "the program's buffer comes back");
        got.extend(wstr(m, base + 0xC00).iter().map(|&u| u64::from(u)));
        let root = put(m, base + 0xE80, b"C:\\");
        got.push(run(ctx, m, "_chdir", &[root]));
        // (The name's digits come from the clock: its letters stay.)
        let template = put(m, base + 0xF00, b"abXXXXXX");
        got.push(run(ctx, m, "_mktemp_s", &[template, 9]));
        let made = cstr(m, template);
        assert!(made.len() == 8 && made.starts_with(b"ab") && made[2..].iter().all(u8::is_ascii_digit), "{made:?}");
        let template = put(m, base + 0xF40, b"C:\\tXXXXXX");
        assert_eq!(run(ctx, m, "_mktemp", &[template]), template);
        assert_ne!(cstr(m, template), b"C:\\tXXXXXX", "_mktemp wrote the name");
        got
    });
}

/// setlocale's and `_create_locale`'s name with a low half of 0 is a
/// name, not NULL; `_spawnv`'s argument array is read where it is.
#[test]
fn a_name_whose_low_half_is_0_is_no_null_pointer() {
    at_each_base(|ctx, m, base| {
        let mut got = Vec::new();
        let name = put(m, base, b".1251");
        let answer = run(ctx, m, "setlocale", &[0, name]);
        got.push(cstr(m, answer));
        let utf8 = put(m, base, b".UTF8");
        let locale = run(ctx, m, "_create_locale", &[0, utf8]);
        assert_ne!(locale, 0, "_create_locale");
        got.push(vec![run(ctx, m, "___mb_cur_max_l_func", &[locale]) as u8]);
        let wide = put_wide(m, base + 0x40, ".1250");
        let answer = run(ctx, m, "_wsetlocale", &[0, wide]);
        got.push(wide_text(m, answer).into_bytes());
        // An argv: two strings and the NULL that ends it.
        let (first, second) = (put(m, base + 0x100, b"tool"), put(m, base + 0x140, b"-v"));
        let argv = pointers(m, base + 0x200, &[first, second, 0]);
        for item in process::read_array(m, argv, false) {
            got.push(item.iter().map(|&u| u as u8).collect());
        }
        got
    });
}

/// A FILE and a `_locale_t` are blocks of OTW's heap, all below 4 GiB:
/// a pointer above it whose low half is one of them is neither, and
/// closes, frees or reads none (fclose closed the stream at the low
/// half, `_free_locale` freed the locale there, the `_l` calls converted
/// in it).
#[test]
fn a_pointer_above_4_gib_is_none_of_the_runtimes_streams_or_locales() {
    let (ctx, mut m) = x64();
    let _drive = crate::win32::crt::TestDir::drive("ucrt-high2247-objects");
    let path = put(&mut m, HEAP + 0x100, b"C:\\STREAM21.TXT");
    let mode = put(&mut m, HEAP + 0x140, b"w+b");
    let stream = run(&ctx, &mut m, "fopen", &[path, mode]);
    assert!(stream != 0 && stream < 1 << 32);
    let alias = (1 << 32) | stream;
    let data = put(&mut m, HEAP + 0x180, b"abcd");
    assert_eq!(run(&ctx, &mut m, "fclose", &[alias]) as u32, u32::MAX, "no stream of OTW's");
    assert_eq!(run(&ctx, &mut m, "_pclose", &[alias]) as u32, u32::MAX);
    assert_eq!(run(&ctx, &mut m, "fwrite", &[data, 1, 4, alias]), 0);
    assert_eq!(run(&ctx, &mut m, "_fileno", &[alias]) as u32, u32::MAX);
    assert_eq!(run(&ctx, &mut m, "setvbuf", &[alias, 0, 4, 0]), 0, "_IONBF for no stream changes none");
    assert!(!state(&ctx, |s| s.buffers.get(&(stream as u32)).is_some_and(|b| b.unbuffered)), "the stream at the low half keeps its buffer");
    // The stream at the low half is still open and writes.
    assert_eq!(run(&ctx, &mut m, "fwrite", &[data, 1, 4, stream]), 4);
    assert_eq!(run(&ctx, &mut m, "ftell", &[stream]), 4);
    assert_eq!(run(&ctx, &mut m, "fclose", &[stream]), 0);
    assert_eq!(run(&ctx, &mut m, "fclose", &[stream]) as u32, u32::MAX, "closed once");

    let name = put(&mut m, HEAP + 0x200, b".UTF8");
    let locale = run(&ctx, &mut m, "_create_locale", &[0, name]);
    assert!(locale != 0 && locale < 1 << 32);
    let alias = (1 << 32) | locale;
    assert_eq!(run(&ctx, &mut m, "___mb_cur_max_l_func", &[locale]), 4, "UTF-8");
    assert_eq!(run(&ctx, &mut m, "___mb_cur_max_l_func", &[alias]), 1, "none of OTW's: the current locale, C");
    assert_eq!(run(&ctx, &mut m, "_free_locale", &[alias]), 0);
    assert_eq!(run(&ctx, &mut m, "___mb_cur_max_l_func", &[locale]), 4, "still there");
    assert_eq!(run(&ctx, &mut m, "_free_locale", &[locale]), 0);
    assert_eq!(run(&ctx, &mut m, "___mb_cur_max_l_func", &[locale]), 1, "freed once");
    nothing_low(&m);
}
