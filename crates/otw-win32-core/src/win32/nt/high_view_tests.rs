//! A copy-on-write view of a file at an address above 4 GiB (#2525): the
//! calls Firefox maps an entry of its archives into a JavaScript buffer
//! with, which it repeats for good while the view fails.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::va_tests::{call, x64, Space, CAGE};
use crate::win32::{ApiContext, GuestMemory};

const NAME: u32 = 0x3000;
const OUT: u64 = 0x7000;
const FILE_MAP_COPY: u64 = 1;
const FILE_MAP_READ: u64 = 4;
const COMMIT_RESERVE: u64 = 0x3000;
const RELEASE: u64 = 0x8000;

/// The archive: three 64 KiB blocks of 1, 2 and 3, and 0x123 bytes of 4.
fn archive() -> Vec<u8> {
    let mut bytes: Vec<u8> = [1u8, 2, 3].into_iter().flat_map(|b| vec![b; 0x1_0000]).collect();
    bytes.extend([4; 0x123]);
    bytes
}

struct Mapped {
    ctx: ApiContext,
    m: Space,
    mapping: u64,
    file: ::std::path::PathBuf,
    _drive: crate::win32::crt::TestDir,
}

impl Mapped {
    /// A 64-bit process with a read-only mapping of the archive.
    fn new(name: &str) -> Mapped {
        let drive = crate::win32::crt::TestDir::drive(&format!("high-view-{name}"));
        let file = drive.join("omni.ja");
        ::std::fs::write(&file, archive()).unwrap();
        let (ctx, mut m) = x64();
        m.write_bytes(NAME, b"C:\\omni.ja\0").unwrap();
        let open = call(&ctx, &mut m, "CreateFileA", &[u64::from(NAME), 0x8000_0000, 7, 0, 3, 0, 0]);
        assert_ne!(open as u32, u32::MAX);
        let mapping = call(&ctx, &mut m, "CreateFileMappingW", &[open, 0, 2, 0, 0, 0]);
        assert_ne!(mapping, 0);
        Mapped { ctx, m, mapping, file, _drive: drive }
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        call(&self.ctx, &mut self.m, name, args)
    }

    fn view(&mut self, access: u64, offset: u64, length: u64, at: u64) -> u64 {
        let mapping = self.mapping;
        self.call("MapViewOfFileEx", &[mapping, access, 0, offset, length, at])
    }

    fn error(&self) -> u32 {
        self.ctx.shared.borrow().last_error
    }

    /// VirtualQuery at `at`: base, allocation base, allocation protection,
    /// size, state, protection, type.
    fn query(&mut self, at: u64) -> [u64; 7] {
        assert_eq!(self.call("VirtualQuery", &[at, OUT, 48]), 48);
        let b = self.m.read_bytes_at(OUT, 48).unwrap();
        let wide = |o: usize| u64::from_le_bytes(b[o..o + 8].try_into().unwrap());
        let word = |o: usize| u64::from(u32::from_le_bytes(b[o..o + 4].try_into().unwrap()));
        [wide(0), wide(8), word(16), wide(24), word(32), word(36), word(40)]
    }
}

#[test]
fn firefoxs_loop_ends_at_its_first_view() {
    let mut p = Mapped::new("loop");
    let mut tries = 0;
    // (Its random address, reserved and freed, then the view there.)
    let view = loop {
        tries += 1;
        assert!(tries < 4, "it would go on for good");
        let want = CAGE + tries * 0x100_0000;
        let room = p.call("VirtualAlloc", &[want, 0x2_1000, COMMIT_RESERVE, 4]);
        assert_eq!(room, want);
        assert_eq!(p.call("VirtualFree", &[room, 0, RELEASE]), 1);
        let view = p.view(FILE_MAP_COPY, 0x1_0000, 0x2_0123, room);
        if view != 0 {
            assert_eq!(view, want, "where it was asked for");
            break view;
        }
    };
    assert_eq!(tries, 1);
    // The file's bytes from the offset, zeros after them in the last page.
    let bytes = p.m.read_bytes_at(view, 0x2_1000).unwrap();
    assert_eq!(bytes[..0x2_0123], archive()[0x1_0000..]);
    assert!(bytes[0x2_0123..].iter().all(|&b| b == 0));
}

#[test]
fn what_the_program_writes_there_is_its_own() {
    let mut p = Mapped::new("own");
    let first = p.view(FILE_MAP_COPY, 0, 0, CAGE);
    let second = p.view(FILE_MAP_COPY, 0, 0, CAGE + 0x100_0000);
    assert_eq!((first, second), (CAGE, CAGE + 0x100_0000));
    p.m.write_bytes_at(first + 5, &[9]).unwrap();
    assert_eq!(p.m.read_bytes_at(second + 5, 1).unwrap(), [1]);
    assert_eq!(p.call("UnmapViewOfFile", &[first]), 1);
    assert_eq!(::std::fs::read(&p.file).unwrap(), archive(), "nothing reaches the file");
    assert_eq!(p.m.read_bytes_at(second + 0x3_0000, 1).unwrap(), [4], "the other view stays");
}

#[test]
fn a_query_shows_a_view_and_unmapping_it_frees_the_place() {
    let mut p = Mapped::new("query");
    let view = p.view(FILE_MAP_COPY, 0, 0x1_0001, CAGE);
    assert_eq!(p.query(view + 0x1234), [view + 0x1000, view, 8, 0x1_0000, 0x1000, 8, 0x4_0000]);
    // VirtualFree does not take it away.
    assert_eq!(p.call("VirtualFree", &[view, 0, RELEASE]), 0);
    assert_eq!(p.error(), 87);
    // Any address in it unmaps it, once; the place is free again.
    assert_eq!(p.call("UnmapViewOfFile", &[view + 0x5000]), 1);
    assert_eq!(p.query(view)[4], 0x1_0000, "MEM_FREE");
    assert_eq!(p.call("UnmapViewOfFile", &[view]), 0);
    assert_eq!(p.call("VirtualAlloc", &[view, 0x1000, COMMIT_RESERVE, 4]), view);
}

#[test]
fn a_view_that_cannot_be_there_says_so() {
    let mut p = Mapped::new("refused");
    // Something there: ERROR_INVALID_ADDRESS, and it stays.
    assert_eq!(p.call("VirtualAlloc", &[CAGE, 0x1000, COMMIT_RESERVE, 4]), CAGE);
    p.m.write_bytes_at(CAGE, &[7]).unwrap();
    assert_eq!((p.view(FILE_MAP_COPY, 0, 0, CAGE), p.error()), (0, 487));
    assert_eq!(p.m.read_bytes_at(CAGE, 1).unwrap(), [7]);
    // Not on 64 KiB: ERROR_MAPPED_ALIGNMENT.
    assert_eq!((p.view(FILE_MAP_COPY, 0, 0, CAGE + 0x100_1000), p.error()), (0, 1132));
    // A view that shares the file's pages is not put there, nor at the
    // address's low half (#2028).
    assert_eq!((p.view(FILE_MAP_READ, 0, 0, CAGE + 0x100_0000), p.error()), (0, 487));
}
