//! MSVCRT's printf and scanf functions by their parts, and the stream
//! functions of #2256 and #2257 that the kept lines of `crt2256.c`
//! (`crt2256_tests`) do not reach.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::invalid2424_tests::{Program, Runtime, BUF, HANDLER, WBUF};
use super::msvcrtio::form;
use crate::win32::{GuestMemory, GuestMemoryAt};

#[test]
fn a_name_says_its_arguments() {
    // (The arguments before the values, whether those are in the call.)
    for (name, fixed, variadic) in [
        ("printf_s", 1, true),
        ("_printf_p_l", 2, true),
        ("_vwprintf_s_l", 2, false),
        ("vfwprintf_s", 2, false),
        ("_fprintf_p", 2, true),
        ("sprintf_s", 3, true),
        ("_vsprintf_p_l", 4, false),
        ("_snprintf_s", 4, true),
        ("_vsnwprintf_s", 4, false),
        ("_snprintf_c", 3, true),
        ("_vswprintf_c_l", 4, false),
        ("_scprintf_p", 1, true),
        ("_vcwprintf_p_l", 2, false),
        ("_cprintf", 1, true),
        ("scanf_s", 1, true),
        ("_fwscanf_s_l", 3, true),
        ("sscanf_s", 2, true),
        ("_snwscanf_l", 4, true),
        ("_snscanf", 3, true),
    ] {
        let found = form(name).unwrap_or_else(|| panic!("{name}"));
        assert_eq!((found.fixed(), found.variadic), (fixed, variadic), "{name}");
    }
    // Names of functions that are served elsewhere, or that no DLL has.
    for name in ["printf", "sprintf", "_snprintf", "_printf_s", "vprintf", "sscanf", "snprintf_s", "vscanf_s", "_scprintf_s", "_sprintf_c", "strcpy_s", "_ftol2_sse"] {
        assert!(form(name).is_none(), "{name}");
    }
}

#[test]
fn a_universal_programs_scanf_s_reads_the_sizes() {
    for wide in [true, false] {
        let mut p = Program::new(wide, Runtime::Ucrt);
        let (input, format) = (p.literal(b"one two 3\0"), p.literal(b"%s %s %d\0"));
        // (&first, 8, &second, 8, &number): each size after its buffer.
        let slot = if wide { 8 } else { 4 };
        for (index, value) in [BUF, 8, BUF + 16, 8, WBUF].into_iter().enumerate() {
            p.m.m.write_ptr_at(0x6000 + slot * index as u64, value).unwrap();
        }
        let options = super::invalid2424_tests::Arg::Quad(1);
        let word = super::invalid2424_tests::Arg::Word;
        let args = [options, word(input), word(p.all_ones()), word(format), word(0), word(0x6000)];
        let outcome = p.outcome("__stdio_common_vsscanf", &args).unwrap();
        assert_eq!(outcome.wide.unwrap_or(outcome.value.into()) as u32, 3);
        assert_eq!(p.m.m.read_bytes_at(BUF, 4), Some(b"one\0".to_vec()));
        assert_eq!(p.m.m.read_bytes_at(BUF + 16, 4), Some(b"two\0".to_vec()));
        assert_eq!(p.m.m.read_u32_at(WBUF), Some(3));
    }
}

#[test]
fn lines_of_the_standard_input_are_read() {
    let mut p = Program::new(true, Runtime::Ucrt);
    p.value("_set_invalid_parameter_handler", &[HANDLER]);
    ::std::fs::write(p.drive.join("lines.txt"), b"first\nsecond\nthe third\nlast").unwrap();
    let (file, mode, input) = (p.literal(b"lines.txt\0"), p.literal(b"r\0"), p.value("__acrt_iob_func", &[0]));
    assert_ne!(p.value("freopen", &[file, mode, input]), 0);
    assert_eq!(p.value("gets", &[BUF]), BUF);
    assert_eq!(p.m.m.read_bytes_at(BUF, 6), Some(b"first\0".to_vec()));
    assert_eq!(p.value("_getws", &[WBUF]), WBUF);
    assert_eq!(super::wstr(&mut p.m, WBUF), "second".encode_utf16().collect::<Vec<_>>());
    // One that does not fit is read to its end all the same.
    assert_eq!(p.value("_getws_s", &[WBUF, 4]), 0);
    assert_eq!((p.errno(), p.m.runs, p.m.m.read_u16_at(WBUF)), (34, 1, Some(0)));
    assert_eq!(p.value("gets", &[BUF]), BUF, "the last line has no newline");
    assert_eq!(p.m.m.read_bytes_at(BUF, 5), Some(b"last\0".to_vec()));
    assert_eq!(p.value("gets", &[BUF]), 0);
}

#[test]
fn a_console_format_answers_its_length() {
    let mut p = Program::new(true, Runtime::Ucrt);
    p.m.m.write_ptr_at(0x6000, 42).unwrap();
    let format = p.literal(b"\0");
    assert_eq!(p.value("__conio_common_vcprintf", &[0, format, 0, 0x6000]), 0);
    assert_eq!(p.value("__conio_common_vcprintf", &[0, 0, 0, 0x6000]) as u32, u32::MAX);
    assert_eq!(p.errno(), 22);
}

#[test]
fn a_numbered_wide_format_goes_to_a_stream() {
    let mut p = Program::new(true, Runtime::Ucrt);
    let stream = p.stream();
    p.m.m.write_ptr_at(0x6000, 1).unwrap();
    p.m.m.write_ptr_at(0x6008, 2).unwrap();
    let format = p.literal(&"%2$d-%1$d\0".encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>());
    assert_eq!(p.value("__stdio_common_vfwprintf_p", &[0, stream, format, 0, 0x6000]), 3);
    p.value("fflush", &[stream]);
    assert_eq!(::std::fs::read(p.drive.join("inv2424.tmp")).unwrap(), b"2-1");
}
