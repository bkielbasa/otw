//! `pipe2490.c`'s flushes, FlushFileBuffers and NtFlushBuffersFile,
//! replayed line for line in a 64-bit and a 32-bit process (#2492).

use crate::win32::ipc::file_event::tests::replay;

const WINDOWS: &str = include_str!("../testdata/pipe2490-flush-windows.txt");

#[test]
fn a_64_bit_programs_flush_of_a_pipe_waits_for_its_reader_as_on_windows() {
    assert_eq!(replay(WINDOWS, true), 76);
}

#[test]
fn a_32_bit_programs_flush_of_a_pipe_waits_for_its_reader_as_on_windows() {
    assert_eq!(replay(WINDOWS, false), 76);
}
