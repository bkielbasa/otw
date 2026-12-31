//! fscanf of text-mode files with CR LF line ends, in 32 and 64 bit.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::tests::Sparse;
use super::*;

const PATH: u32 = 0x1000;
const MODE: u32 = 0x1100;
const FORMAT: u32 = 0x1200;
const OUT: u32 = 0x1300;
const LIST: u32 = 0x1400;

/// The process's memory, of 32 or 64 bit pointers.
#[derive(Default)]
struct Memory {
    bytes: Sparse,
    x86: bool,
}

impl GuestMemory for Memory {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.bytes.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.bytes.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.bytes.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        if self.x86 {
            4
        } else {
            8
        }
    }
}

struct P {
    ctx: ApiContext,
    m: Memory,
    file: u64,
}

impl P {
    /// `text` in a file, opened "r".
    fn open(x86: bool, name: &str, text: &str) -> Self {
        let drive = crate::win32::crt::TestDir::drive(&format!("scan-{name}-{x86}")).kept();
        std::fs::write(drive.join("SCAN.TXT"), text).unwrap();
        let mut p = Self { ctx: ApiContext::default(), m: Memory { x86, ..Memory::default() }, file: 0 };
        p.m.write_bytes(PATH, b"C:\\SCAN.TXT\0").unwrap();
        p.m.write_bytes(MODE, b"r\0").unwrap();
        p.file = p.crt("fopen", &[u64::from(PATH), u64::from(MODE)]);
        assert_ne!(p.file, 0);
        p
    }

    fn crt(&mut self, name: &str, args: &[u64]) -> u64 {
        super::super::call(&self.ctx, &mut self.m, name, args).unwrap_or_else(|| panic!("{name}")).wide.unwrap()
    }

    /// fscanf(file, "%u,%u"): the answer and the two numbers.
    fn pair(&mut self) -> (i32, u32, u32) {
        self.m.write_bytes(FORMAT, b"%u,%u\0").unwrap();
        let size = self.m.ptr_size();
        for (i, out) in [OUT, OUT + 4].into_iter().enumerate() {
            let _ = self.m.write_bytes(LIST + i as u32 * size, &u64::from(out).to_le_bytes()[..size as usize]);
        }
        let got = self.crt("__stdio_common_vfscanf", &[0, self.file, u64::from(FORMAT), 0, u64::from(LIST)]) as i32;
        (got, self.m.read_u32(OUT).unwrap(), self.m.read_u32(OUT + 4).unwrap())
    }
}

#[test]
fn each_scan_takes_up_where_the_last_left_off() {
    for x86 in [true, false] {
        let mut p = P::open(x86, "lines", "1,2\r\n3,4\r\n5,6\r\n");
        assert_eq!(p.pair(), (2, 1, 2), "x86 {x86}");
        assert_eq!(p.crt("feof", &[p.file]), 0);
        assert_eq!(p.crt("ftell", &[p.file]) as u32, 3, "x86 {x86}");
        assert_eq!(p.pair(), (2, 3, 4), "x86 {x86}");
        assert_eq!(p.pair(), (2, 5, 6), "x86 {x86}");
        assert_eq!(p.pair().0, -1, "x86 {x86}");
        assert_ne!(p.crt("feof", &[p.file]), 0, "x86 {x86}");
    }
}

/// Past one fill of the buffer, pairs that lie across two among them.
#[test]
fn a_file_longer_than_the_buffer_gives_every_line() {
    let text: String = (0..2000).map(|i| format!("{i},{}\r\n", i * 7)).collect();
    for x86 in [true, false] {
        let mut p = P::open(x86, "long", &text);
        for i in 0..2000 {
            assert_eq!(p.pair(), (2, i, i * 7), "x86 {x86}");
        }
        assert_eq!(p.pair().0, -1, "x86 {x86}");
        assert_ne!(p.crt("feof", &[p.file]), 0, "x86 {x86}");
    }
}
