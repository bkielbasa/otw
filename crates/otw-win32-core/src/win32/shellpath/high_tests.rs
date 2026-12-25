//! SHELL32's old path functions and OLE string conversions of a 64-bit
//! program whose paths and buffers are above 4 GiB (#2028): read and
//! written at their whole addresses, the pointers into a path handed back
//! whole. The same calls below 4 GiB and above it give the same answers,
//! and the run above writes nothing in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory};

const LOW: u64 = 0x0010_0000;
const HEAP: u64 = 0x8_0000_0000;

struct Run {
    ctx: ApiContext,
    m: High,
    base: u64,
    lines: Vec<String>,
}

impl Run {
    /// SHELL32's `name`; an answer inside the run's memory as its offset.
    fn call(&mut self, name: &str, args: &[u64]) {
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "SHELL32.dll", &import, &Args::new(args.to_vec(), true), 0);
        let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
        let answer = outcome.wide.unwrap_or(u64::from(outcome.value));
        let shown = if answer >= self.base && answer < self.base + 0x1_0000 { format!("+{:x}", answer - self.base) } else { format!("{answer:x}") };
        self.lines.push(format!("{name}: {shown}"));
    }

    fn put(&mut self, offset: u64, bytes: &[u8]) -> u64 {
        self.m.write_bytes_at(self.base + offset, bytes).unwrap();
        self.base + offset
    }

    fn wide(&mut self, offset: u64, text: &str) -> u64 {
        let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        self.put(offset, &bytes)
    }

    fn note(&mut self, va: u64, count: usize) {
        let bytes = self.m.read_bytes_at(va, count).unwrap();
        self.lines.push(format!("  {bytes:02x?}"));
    }
}

fn run(base: u64) -> (Vec<String>, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut r = Run { ctx, m: High::new(), base, lines: Vec::new() };
    let out = base + 0x8000;
    // The OLE conversions: counted and up to the terminator.
    let ansi = r.put(0x100, b"Hello\0");
    r.call("StrToOleStrN", &[out, 16, ansi, 3]);
    r.note(out, 8);
    let wide = r.wide(0x200, "World");
    r.call("OleStrToStrN", &[out, 16, wide, u64::from(u32::MAX)]);
    r.note(out, 6);
    r.call("StrToOleStrAW", &[out, ansi]);
    r.note(out, 12);
    r.call("StrToOleStrAW", &[out, wide]);
    r.note(out, 12);
    // The path functions, ANSI and UTF-16.
    for wide in [false, true] {
        let text = |r: &mut Run, offset: u64, s: &str| if wide { r.wide(offset, s) } else { r.put(offset, &[s.as_bytes(), &[0]].concat()) };
        let path = text(&mut r, 0x1000, "C:\\Dir");
        r.call("PathAddBackslashAW", &[path]);
        let more = text(&mut r, 0x1100, "\\Sub\\file.txt");
        r.call("PathAppendAW", &[path, more]);
        r.note(path, 40);
        r.call("PathFindExtensionAW", &[path]);
        r.call("PathFindFileNameAW", &[path]);
        r.call("PathGetDriveNumberAW", &[path]);
        r.call("PathIsRootAW", &[path]);
        r.call("PathRemoveFileSpecAW", &[path]);
        r.note(path, 40);
        let (directory, file) = (text(&mut r, 0x1200, "D:\\a\\b"), text(&mut r, 0x1300, "..\\c.ini"));
        r.call("PathCombineAW", &[out, directory, file]);
        r.note(out, 20);
        let quoted = text(&mut r, 0x1400, "\"C:\\x y\"");
        r.call("PathUnquoteSpacesAW", &[quoted]);
        r.note(quoted, 18);
        let args = text(&mut r, 0x1500, "app.exe -v");
        r.call("PathGetArgsAW", &[args]);
    }
    (r.lines, r.m)
}

#[test]
fn shell32s_old_path_functions_take_a_64_bit_programs_addresses_whole() {
    let (low, _) = run(LOW);
    let (high, m) = run(HEAP);
    assert_eq!(high, low);
    // (The ANSI path's extension at +0x100f: "C:\Dir\Sub\file.txt".)
    assert!(low.iter().any(|l| l == "PathFindExtensionAW: +100f"), "{low:#?}");
    assert!(low.iter().any(|l| l == "PathCombineAW: +8000"), "{low:#?}");
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}
