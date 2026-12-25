//! The profile functions of a 64-bit program whose names, values, file
//! names and buffers are above 4 GiB (#2028): read and written at their
//! whole addresses. The same calls with everything below 4 GiB and above
//! it give the same answers, the file the same bytes, and the run above
//! writes nothing in the low 64 KiB.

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
    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "KERNEL32.dll", &import, &Args::new(args.to_vec(), true), 0);
        let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    }

    /// `text` at `offset` from the run's base, UTF-16 for a W function.
    fn text(&mut self, offset: u64, text: &str, wide: bool) -> u64 {
        let va = self.base + offset;
        let bytes: Vec<u8> = if wide { text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect() } else { [text.as_bytes(), &[0]].concat() };
        self.m.write_bytes_at(va, &bytes).unwrap();
        va
    }

    /// What a call answered and the `count` bytes at its buffer.
    fn note(&mut self, what: &str, answer: u64, buffer: u64, count: usize) {
        let bytes = self.m.read_bytes_at(buffer, count).unwrap();
        self.lines.push(format!("{what}: {answer} {bytes:02x?}"));
    }
}

fn run(base: u64) -> (Vec<String>, Vec<u8>, High) {
    let drive = crate::win32::crt::TestDir::drive(&format!("inihigh-{base:x}"));
    let root = drive.to_path_buf();
    std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut r = Run { ctx, m: High::new(), base, lines: Vec::new() };
    let out = base + 0x8000;
    for wide in [true, false] {
        let suffix = if wide { "W" } else { "A" };
        let f = r.text(0x100, "app.ini", wide);
        let (s, k, v) = (r.text(0x200, "Main", wide), r.text(0x300, "Name", wide), r.text(0x400, "Value one", wide));
        let answer = r.call(&format!("WritePrivateProfileString{suffix}"), &[s, k, v, f]);
        r.lines.push(format!("write {suffix}: {answer}"));
        let d = r.text(0x500, "dflt  ", wide);
        let answer = r.call(&format!("GetPrivateProfileString{suffix}"), &[s, k, d, out, 64, f]);
        r.note("get", answer, out, 24);
        let missing = r.text(0x600, "Missing", wide);
        let answer = r.call(&format!("GetPrivateProfileString{suffix}"), &[s, missing, d, out, 64, f]);
        r.note("default", answer, out, 12);
        let answer = r.call(&format!("GetPrivateProfileString{suffix}"), &[s, 0, 0, out, 64, f]);
        r.note("keys", answer, out, 12);
        let number = r.text(0x700, "Count", wide);
        let n = r.text(0x780, "42", wide);
        r.call(&format!("WritePrivateProfileString{suffix}"), &[s, number, n, f]);
        let answer = r.call(&format!("GetPrivateProfileInt{suffix}"), &[s, number, 7, f]);
        r.lines.push(format!("int: {answer}"));
        let lines = r.text(0x800, "a=1", wide);
        // The section's second line and its end, past the first.
        let unit = if wide { 2 } else { 1 };
        r.text(0x800 + 4 * unit, "b=2", wide);
        r.text(0x800 + 8 * unit, "", wide);
        let other = r.text(0x900, "Other", wide);
        let answer = r.call(&format!("WritePrivateProfileSection{suffix}"), &[other, lines, f]);
        r.lines.push(format!("section written: {answer}"));
        let answer = r.call(&format!("GetPrivateProfileSection{suffix}"), &[other, out, 64, f]);
        r.note("section", answer, out, 20);
        let answer = r.call(&format!("GetPrivateProfileSectionNames{suffix}"), &[out, 64, f]);
        r.note("names", answer, out, 24);
        let data = base + 0xA00;
        r.m.write_bytes_at(data, &[1, 2, 3, 0xFE]).unwrap();
        let blob = r.text(0xB00, "Blob", wide);
        let answer = r.call(&format!("WritePrivateProfileStruct{suffix}"), &[s, blob, data, 4, f]);
        r.lines.push(format!("struct written: {answer}"));
        let answer = r.call(&format!("GetPrivateProfileStruct{suffix}"), &[s, blob, out, 4, f]);
        r.note("struct", answer, out, 4);
        // WIN.INI's: the plain Profile functions.
        let answer = r.call(&format!("WriteProfileString{suffix}"), &[s, k, v]);
        r.lines.push(format!("win.ini written: {answer}"));
        let answer = r.call(&format!("GetProfileString{suffix}"), &[s, k, d, out, 64]);
        r.note("win.ini", answer, out, 24);
        let answer = r.call(&format!("GetProfileInt{suffix}"), &[s, missing, 9]);
        r.lines.push(format!("win.ini int: {answer}"));
        let answer = r.call(&format!("GetProfileSection{suffix}"), &[s, out, 64]);
        r.note("win.ini section", answer, out, 24);
    }
    let file = std::fs::read(root.join("WINDOWS/app.ini")).unwrap();
    (r.lines, file, r.m)
}

#[test]
fn the_profile_functions_take_a_64_bit_programs_addresses_whole() {
    let (low, low_file, _) = run(LOW);
    let (high, high_file, m) = run(HEAP);
    assert_eq!(high, low);
    assert_eq!(high_file, low_file);
    assert!(String::from_utf8_lossy(&low_file).contains("Name=Value one"), "{low_file:?}");
    assert!(low.iter().any(|l| l == "int: 42"), "{low:?}");
    assert!(low.iter().any(|l| l.starts_with("struct: 1 [01, 02, 03, fe]")), "{low:?}");
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}
