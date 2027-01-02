//! FindFirstStreamW and FindNextStreamW (#2588, #2668; `nana2588.cpp`
//! section `streams`, Server 2022 and 2025, x64 and x86, run 52420323314).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::{High, Sparse};
use crate::win32::{unicode, ApiContext, GuestMemory, GuestMemoryAt};

const STREAM_DATA_BYTES: usize = 600;
const FIND_DATA_BYTES: usize = 592;
const PATH: u32 = 0x1_0000;
const DATA: u32 = 0x2_0000;
const FIND: u32 = 0x3_0000;

struct Harness {
    ctx: ApiContext,
    m: Sparse,
    wide: bool,
}

impl Harness {
    fn new(wide: bool) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = wide;
        Self { ctx, m: Sparse::new(if wide { 8 } else { 4 }), wide }
    }

    fn invalid(&self) -> u64 {
        if self.wide { u64::MAX } else { 0xFFFF_FFFF }
    }

    fn k32(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        self.ctx.shared.borrow_mut().last_error = 0xBAD;
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "KERNEL32.dll", &import, &Args::from_wide(args, self.wide), 0)
            .unwrap_or_else(|| panic!("{name}"));
        assert_eq!(outcome.arg_count, args.len(), "{name}");
        (outcome.wide.unwrap_or(outcome.value.into()), self.ctx.shared.borrow().last_error)
    }

    fn put_w(&mut self, at: u32, text: &str) -> u64 {
        let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        self.m.write_bytes(at, &bytes).unwrap();
        u64::from(at)
    }

    fn fill(&mut self, at: u32, len: usize, byte: u8) -> u64 {
        self.m.write_bytes(at, &vec![byte; len]).unwrap();
        u64::from(at)
    }

    fn stream_data(&mut self, at: u32) -> (i64, String) {
        let raw = self.m.read_bytes(at, 8).unwrap();
        let size = i64::from_le_bytes(raw.try_into().unwrap());
        let name = String::from_utf16_lossy(&unicode::read_wstr(&mut self.m, at + 8));
        (size, name)
    }
}

#[test]
fn find_first_and_next_stream_list_a_files_unnamed_stream_and_end_at_eof() {
    let drive = crate::win32::crt::TestDir::drive("streams2668");
    let dir = drive.join("nana2588");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("plain.txt"), b"12345").unwrap();
    std::fs::write(dir.join("empty.txt"), b"").unwrap();
    let big = std::fs::File::create(dir.join("big.bin")).unwrap();
    big.set_len(5_000_000_005).unwrap();
    drop(big);

    for wide in [true, false] {
        let mut h = Harness::new(wide);
        let invalid = h.invalid();

        // A 5-byte file: `::$DATA` of 5 bytes, then ERROR_HANDLE_EOF twice,
        // then FindClose.
        let path = h.put_w(PATH, "C:\\nana2588\\plain.txt");
        let data = h.fill(DATA, STREAM_DATA_BYTES + 8, 0xCC);
        let (search, _) = h.k32("FindFirstStreamW", &[path, 0, data, 0]);
        assert_ne!(search, invalid, "wide={wide}");
        assert_eq!(h.stream_data(DATA), (5, "::$DATA".into()), "wide={wide}");
        assert_eq!(h.m.read_bytes(DATA + STREAM_DATA_BYTES as u32, 8).unwrap(), vec![0xCC; 8], "no write past 600 bytes");

        h.fill(DATA, STREAM_DATA_BYTES, 0xCC);
        assert_eq!(h.k32("FindNextStreamW", &[search, data]), (0, 38), "plain next wide={wide}");
        assert_eq!(h.m.read_bytes(DATA, 32).unwrap(), vec![0xCC; 32], "untouched on EOF");
        assert_eq!(h.k32("FindNextStreamW", &[search, data]), (0, 38), "plain again wide={wide}");

        // FindNextFileW on a stream search has no file entries.
        let fd = h.fill(FIND, FIND_DATA_BYTES, 0xAA);
        assert_eq!(h.k32("FindNextFileW", &[search, fd]), (0, 18), "wide={wide}");
        assert_eq!(h.m.read_bytes(FIND, 32).unwrap(), vec![0xAA; 32]);

        // High bits set on a 64-bit handle argument are not the search handle.
        if wide {
            assert_eq!(h.k32("FindNextStreamW", &[(1 << 32) | search, data]), (0, 6));
        }

        assert_eq!(h.k32("FindClose", &[search]).0, 1, "wide={wide}");
        assert_eq!(h.k32("FindNextStreamW", &[search, data]), (0, 6), "after FindClose wide={wide}");

        // Empty file (0 bytes) and a file above 4 GiB: both have `::$DATA`.
        for (file, expected) in [("C:\\nana2588\\empty.txt", 0i64), ("C:\\nana2588\\big.bin", 5_000_000_005i64), ("C:\\nana2588\\plain.txt::$DATA", 5i64)] {
            let p = h.put_w(PATH, file);
            let (s, _) = h.k32("FindFirstStreamW", &[p, 0, data, 0]);
            assert_ne!(s, invalid, "{file} wide={wide}");
            assert_eq!(h.stream_data(DATA), (expected, "::$DATA".into()), "{file} wide={wide}");
            assert_eq!(h.k32("FindNextStreamW", &[s, data]), (0, 38), "{file} wide={wide}");
            assert_eq!(h.k32("FindClose", &[s]).0, 1);
        }

        // A folder has no unnamed data stream: INVALID_HANDLE_VALUE and ERROR_HANDLE_EOF.
        let folder = h.put_w(PATH, "C:\\nana2588");
        h.fill(DATA, STREAM_DATA_BYTES, 0xCC);
        assert_eq!(h.k32("FindFirstStreamW", &[folder, 0, data, 0]), (invalid, 38), "folder wide={wide}");
        assert_eq!(h.m.read_bytes(DATA, 32).unwrap(), vec![0xCC; 32], "folder leaves data untouched");

        let folder_stream = h.put_w(PATH, "C:\\nana2588::$DATA");
        assert_eq!(h.k32("FindFirstStreamW", &[folder_stream, 0, data, 0]), (invalid, 5), "folder::$DATA wide={wide}");

        // FindNextStreamW with a FindFirstFileW handle: ERROR_HANDLE_EOF, and
        // the file search itself goes on.
        let pattern = h.put_w(PATH, "C:\\nana2588\\*");
        let (files, _) = h.k32("FindFirstFileW", &[pattern, fd]);
        assert_ne!(files, invalid, "wide={wide}");
        h.fill(DATA, STREAM_DATA_BYTES, 0xCC);
        assert_eq!(h.k32("FindNextStreamW", &[files, data]), (0, 38), "a file search wide={wide}");
        assert_eq!(h.m.read_bytes(DATA, 32).unwrap(), vec![0xCC; 32]);
        assert_eq!(h.k32("FindNextFileW", &[files, fd]).0, 1, "the file search goes on wide={wide}");
        assert_eq!(h.k32("FindClose", &[files]).0, 1);
    }
}

#[test]
fn find_stream_refuses_bad_handles_paths_levels_and_flags() {
    let drive = crate::win32::crt::TestDir::drive("streams2668_err");
    std::fs::write(drive.join("plain.txt"), b"12345").unwrap();

    for wide in [true, false] {
        let mut h = Harness::new(wide);
        let invalid = h.invalid();
        let data = h.fill(DATA, STREAM_DATA_BYTES, 0xCC);
        let path = h.put_w(PATH, "C:\\plain.txt");

        // InfoLevel != 0, dwFlags != 0, or NULL output buffer: ERROR_INVALID_PARAMETER (87).
        assert_eq!(h.k32("FindFirstStreamW", &[path, 1, data, 0]), (invalid, 87));
        assert_eq!(h.k32("FindFirstStreamW", &[path, 0, data, 1]), (invalid, 87));
        assert_eq!(h.k32("FindFirstStreamW", &[path, 0, 0, 0]), (invalid, 87));

        // NULL or empty path, missing folder, missing file, file with trailing backslash.
        let empty = h.put_w(PATH + 0x200, "");
        let no_dir = h.put_w(PATH + 0x300, "C:\\missing_dir\\plain.txt");
        let no_file = h.put_w(PATH + 0x400, "C:\\missing.txt");
        let as_dir = h.put_w(PATH + 0x500, "C:\\plain.txt\\");
        assert_eq!(h.k32("FindFirstStreamW", &[0, 0, data, 0]), (invalid, 3));
        assert_eq!(h.k32("FindFirstStreamW", &[empty, 0, data, 0]), (invalid, 3));
        assert_eq!(h.k32("FindFirstStreamW", &[no_dir, 0, data, 0]), (invalid, 3));
        assert_eq!(h.k32("FindFirstStreamW", &[no_file, 0, data, 0]), (invalid, 2));
        assert_eq!(h.k32("FindFirstStreamW", &[as_dir, 0, data, 0]), (invalid, 267));
        assert_eq!(h.m.read_bytes(DATA, 32).unwrap(), vec![0xCC; 32], "nothing written on failure");

        // Non-search handles in FindNextStreamW: ERROR_INVALID_HANDLE (6).
        let (event, _) = h.k32("CreateEventA", &[0, 0, 0, 0]);
        let (file, _) = h.k32("CreateFileW", &[path, 0x8000_0000, 7, 0, 3, 0x80, 0]);
        assert_ne!(file, invalid);
        for bad in [invalid, 0, 0x1234, event, file] {
            assert_eq!(h.k32("FindNextStreamW", &[bad, data]), (0, 6), "bad={bad:#x} wide={wide}");
        }
        assert_eq!(h.m.read_bytes(DATA, 32).unwrap(), vec![0xCC; 32]);
        h.k32("CloseHandle", &[event]);
        h.k32("CloseHandle", &[file]);
    }
}

#[test]
fn find_stream_reads_and_writes_above_4_gib() {
    let drive = crate::win32::crt::TestDir::drive("streams2668_high");
    std::fs::write(drive.join("high.txt"), b"abcdefg").unwrap();

    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let k32 = |ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]| {
        let outcome = SystemCalls::call(ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0)
            .unwrap_or_else(|| panic!("{name}"));
        (outcome.wide.unwrap_or(u64::from(outcome.value)), ctx.shared.borrow().last_error)
    };
    // Both pointers have 0 in their low 32 bits.
    let path = 0x8_0000_0000u64;
    let data = 0x9_0000_0000u64;
    let bytes: Vec<u8> = "C:\\high.txt".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    m.write_bytes_at(path, &bytes).unwrap();
    m.write_bytes_at(data, &[0xCC; STREAM_DATA_BYTES]).unwrap();

    let (search, _) = k32(&ctx, &mut m, "FindFirstStreamW", &[path, 0, data, 0]);
    assert_ne!(search, u64::MAX);
    assert_eq!(m.read_u64_at(data), Some(7));
    assert_eq!(String::from_utf16_lossy(&unicode::read_wstr_at(&mut m, data + 8)), "::$DATA");
    assert_eq!(k32(&ctx, &mut m, "FindNextStreamW", &[search, data]), (0, 38));
    assert_eq!(k32(&ctx, &mut m, "FindClose", &[search]).0, 1);

    let low_touched: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(low_touched.is_empty(), "low 64 KiB touched: {low_touched:x?}");
}
