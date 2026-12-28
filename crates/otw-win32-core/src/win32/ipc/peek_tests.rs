//! `pipe2490.c`'s peeks, by FSCTL_PIPE_PEEK and by PeekNamedPipe,
//! replayed line for line in a 64-bit and a 32-bit process (#2491).

use crate::win32::ipc::file_event::tests::replay;

const WINDOWS: &str = include_str!("../testdata/pipe2490-peek-windows.txt");

#[test]
fn a_64_bit_programs_peeks_through_ntdll_say_what_windows_says() {
    assert_eq!(replay(WINDOWS, true), 49);
}

#[test]
fn a_32_bit_programs_peeks_through_ntdll_say_what_windows_says() {
    assert_eq!(replay(WINDOWS, false), 49);
}
