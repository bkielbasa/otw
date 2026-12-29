//! Pointers above 4 GiB that were cut inside a helper, or under another
//! name than `args[N]` (#2246): each call made once with its pointers
//! below 4 GiB and once above, where the answers have to be the same and
//! nothing may be read from or written at the low halves.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

/// Where the program's data is below 4 GiB, and above: a low half of
/// 0x10000, where nothing is.
const LOW: u64 = 0x0050_0000;
const HIGH: u64 = 0x8_0001_0000;

struct Program {
    ctx: ApiContext,
    m: High,
}

impl Program {
    fn new() -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        Self { ctx, m: High::new() }
    }

    fn import(&mut self, dll: &str, import: &ImportName, args: &[u64]) -> u64 {
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, dll, import, &Args::new(args.to_vec(), true), 0);
        let outcome = outcome.unwrap_or_else(|| panic!("{import:?} not handled"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    }

    fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> u64 {
        self.import(dll, &ImportName::ByName(name.into()), args)
    }

    fn put(&mut self, at: u64, bytes: &[u8]) -> u64 {
        self.m.write_bytes_at(at, bytes).unwrap();
        at
    }

    fn wide(&mut self, at: u64, text: &str) -> u64 {
        let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        self.put(at, &bytes)
    }

    fn ints(&mut self, at: u64, values: &[i32]) -> u64 {
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        self.put(at, &bytes)
    }

    fn low_half_untouched(&self) {
        let written: Vec<u32> = (0..0x3_0000u32).filter(|a| self.m.low.memory.0.contains_key(a)).take(4).collect();
        assert!(written.is_empty(), "written at the low halves: {written:x?}");
    }
}

/// `run` with its data below and above 4 GiB: the same answer, returned.
fn low_and_high<T: PartialEq + ::core::fmt::Debug>(run: impl Fn(&mut Program, u64) -> T) -> T {
    let low = run(&mut Program::new(), LOW);
    let mut program = Program::new();
    let high = run(&mut program, HIGH);
    assert_eq!(high, low, "above 4 GiB (left) as below (right)");
    program.low_half_untouched();
    low
}

/// The bytes of the BSTR `bstr` and the length before them.
fn bstr(p: &mut Program, bstr: u64) -> (u32, Vec<u8>) {
    let bytes = p.m.read_u32_at(bstr - 4).unwrap();
    (bytes, p.m.read_bytes_at(bstr, bytes as usize + 2).unwrap())
}

#[test]
fn bstrs_are_made_from_text_above_4_gib() {
    let made = low_and_high(|p, base| {
        let ole = |p: &mut Program, ordinal: u16, args: &[u64]| p.import("OLEAUT32.dll", &ImportName::Ordinal(ordinal), args);
        let text = p.wide(base, "Hello");
        let mut made = Vec::new();
        // SysAllocString, SysAllocStringLen, SysAllocStringByteLen.
        for (ordinal, args) in [(2, vec![text]), (4, vec![text, 3]), (150, vec![text, 4])] {
            let string = ole(p, ordinal, &args);
            assert_ne!(string, 0, "#{ordinal}");
            made.push(bstr(p, string));
            // SysStringLen, SysStringByteLen.
            made.push((ole(p, 7, &[string]) as u32, vec![]));
            made.push((ole(p, 149, &[string]) as u32, vec![]));
        }
        // SysReAllocString, SysReAllocStringLen: the variable up there
        // too.
        let old = ole(p, 2, &[text]);
        let variable = p.put(base + 0x100, &old.to_le_bytes());
        let other = p.wide(base + 0x200, "Other");
        assert_eq!(ole(p, 3, &[variable, other]), 1);
        let now = p.m.read_u64_at(variable).unwrap();
        made.push(bstr(p, now));
        assert_eq!(ole(p, 5, &[variable, text, 2]), 1);
        let now = p.m.read_u64_at(variable).unwrap();
        made.push(bstr(p, now));
        made
    });
    let units = |text: &str| -> Vec<u8> { text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect() };
    assert_eq!(made[..3], [(10, units("Hello")), (5, vec![]), (10, vec![])]);
    assert_eq!((made[3].clone(), made[6].clone()), ((6, units("Hel")), (4, units("He"))));
    assert_eq!(made[9..], [(10, units("Other")), (4, units("He"))]);
}

#[test]
fn a_bstr_above_4_gib_has_its_own_length() {
    let mut p = Program::new();
    p.put(HIGH, &[8, 0, 0, 0]);
    p.m.write_u32_at(HIGH & 0xFFFF_FFFF, 100).unwrap();
    for (ordinal, length) in [(7, 4), (149, 8)] {
        assert_eq!(p.import("OLEAUT32.dll", &ImportName::Ordinal(ordinal), &[HIGH + 4]), length, "#{ordinal}");
    }
}

#[test]
fn a_type_librarys_path_is_read_above_4_gib() {
    // A file that is there and holds no library: found by its name, where
    // the text at the low half names none (TYPE_E_CANTLOADLIBRARY).
    let drive = crate::win32::crt::TestDir::drive("typelib-high");
    std::fs::write(drive.join("plain.tlb"), b"no library").unwrap();
    let read = low_and_high(|p, base| {
        let path = p.wide(base, "C:\\plain.tlb");
        let out = p.put(base + 0x100, &[0xAA; 8]);
        let code = p.call("OLEAUT32.dll", "LoadTypeLib", &[path, out]) as u32;
        (code, p.m.read_u64_at(out))
    });
    assert_eq!(read, (0x8002_8029, Some(0)), "TYPE_E_INVALIDSTATE, no library");
}

#[test]
fn a_broadcasts_result_is_written_above_4_gib() {
    // SendMessageTimeoutW(HWND_BROADCAST, WM_NULL, 0, 0, 0, 100, &result).
    let (answer, result) = low_and_high(|p, base| {
        let result = p.put(base, &[0xAA; 8]);
        let answer = p.call("USER32.dll", "SendMessageTimeoutW", &[0xFFFF, 0, 0, 0, 0, 100, result]);
        (answer, p.m.read_u64_at(result).unwrap())
    });
    assert_eq!(answer, 1);
    assert_ne!(result, 0xAAAA_AAAA_AAAA_AAAA, "written");
}

/// The bits of a metafile `draw` recorded on a DC of its own.
fn recorded(p: &mut Program, base: u64, draw: impl Fn(&mut Program, u64, u64)) -> Vec<u8> {
    let dc = p.call("GDI32.dll", "CreateMetaFileW", &[0]);
    assert_ne!(dc, 0);
    draw(p, dc, base);
    let metafile = p.call("GDI32.dll", "CloseMetaFile", &[dc]);
    let size = p.call("GDI32.dll", "GetMetaFileBitsEx", &[metafile, 0, 0]);
    let out = base + 0x8000;
    assert_eq!(p.call("GDI32.dll", "GetMetaFileBitsEx", &[metafile, size, out]), size);
    p.m.read_bytes_at(out, size as usize).unwrap()
}

#[test]
fn a_metafile_records_points_text_and_bitmaps_from_above_4_gib() {
    let gdi = |p: &mut Program, name: &str, args: &[u64], wanted: u64| assert_eq!(p.call("GDI32.dll", name, args), wanted, "{name}");
    let bits = low_and_high(|p, base| {
        recorded(p, base, |p, dc, base| {
            let points = p.ints(base, &[0x111, 0x222, 0x333, 0x444, 0x555, 0x666]);
            gdi(p, "Polyline", &[dc, points, 3], 1);
            gdi(p, "Polygon", &[dc, points, 3], 1);
            let counts = p.ints(base + 0x40, &[3]);
            gdi(p, "PolyPolygon", &[dc, points, counts, 1], 1);
            // Text, its rectangle (ETO_CLIPPED) and its cells.
            let text = p.put(base + 0x80, b"Metafile");
            let rect = p.ints(base + 0xA0, &[0x101, 0x202, 0x303, 0x404]);
            let cells = p.ints(base + 0xC0, &[0x51, 0x52, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58]);
            gdi(p, "TextOutA", &[dc, 1, 2, text, 8], 1);
            gdi(p, "ExtTextOutA", &[dc, 1, 2, 4, rect, text, 8, cells], 1);
            let wide = p.wide(base + 0x100, "Wide");
            gdi(p, "ExtTextOutW", &[dc, 1, 2, 4, rect, wide, 4, cells], 1);
            // Escape(MFCOMMENT).
            p.call("GDI32.dll", "Escape", &[dc, 15, 8, text, 0]);
            // A 1 x 1 bitmap of 32 bits: BITMAPINFOHEADER, the pixel.
            let mut header = Vec::new();
            header.extend(40u32.to_le_bytes());
            header.extend(1i32.to_le_bytes());
            header.extend(1i32.to_le_bytes());
            header.extend([1, 0, 32, 0]);
            header.extend([0; 24]);
            let info = p.put(base + 0x200, &header);
            let pixel = p.put(base + 0x300, &[0x5A, 0x5B, 0x5C, 0x5D]);
            p.call("GDI32.dll", "StretchDIBits", &[dc, 0, 0, 1, 1, 0, 0, 1, 1, pixel, info, 0, 0x00CC_0020]);
            p.call("GDI32.dll", "SetDIBitsToDevice", &[dc, 0, 0, 1, 1, 0, 0, 0, 1, pixel, info, 0]);
            let brush = p.call("GDI32.dll", "CreateSolidBrush", &[0x0012_3456]);
            p.call("USER32.dll", "FillRect", &[dc, rect, brush]);
        })
    });
    // What was recorded is the program's, not zeros.
    let holds = |wanted: &[u8]| bits.windows(wanted.len()).filter(|w| *w == wanted).count();
    assert_eq!(holds(&[0x11, 1, 0x22, 2, 0x33, 3, 0x44, 4, 0x55, 5, 0x66, 6]), 3, "the points of three records");
    assert_eq!(holds(b"Metafile"), 3, "TextOut, ExtTextOut, Escape");
    assert_eq!(holds(b"Wide"), 1);
    assert_eq!(holds(&[0x51, 0, 0x52, 0, 0x53, 0, 0x54, 0]), 2, "the cells");
    assert_eq!(holds(&[0x5A, 0x5B, 0x5C, 0x5D]), 2, "the bitmaps' pixel");
}

#[test]
fn text_on_a_mirrored_dc_is_read_above_4_gib() {
    // "Hi:" is drawn ":Hi" there, a cell with each character.
    let shown = low_and_high(|p, base| {
        let dc = p.call("GDI32.dll", "CreateCompatibleDC", &[0]);
        p.call("GDI32.dll", "SetLayout", &[dc, 1]);
        let narrow = p.put(base, b"Hi:\0");
        let wide = p.wide(base + 0x20, "Hi:");
        let cells = p.ints(base + 0x40, &[40, 50, 60]);
        let mut shown = Vec::new();
        for (name, args) in [
            ("TextOutA", vec![dc, 0, 0, narrow, 3]),
            ("ExtTextOutA", vec![dc, 0, 0, 0, 0, narrow, 3, cells]),
            ("ExtTextOutW", vec![dc, 0, 0, 0, 0, wide, 3, cells]),
        ] {
            let cut: Vec<u32> = args.iter().map(|&a| a as u32).collect();
            let ctx = p.ctx.clone();
            let m = &mut p.m;
            shown.push(crate::win32::x64::as_call(&ctx, &args, || {
                let made = crate::win32::gdi::rtlrun::rewrite(&ctx, m, name, &cut).unwrap_or_else(|| panic!("{name}: another order"));
                let ext = name.starts_with("Ext");
                let text = m.read_bytes(made.args[if ext { 5 } else { 3 }], if name.ends_with('W') { 6 } else { 3 }).unwrap();
                (text, if ext { m.read_bytes(made.args[7], 12).unwrap() } else { Vec::new() })
            }));
        }
        shown
    });
    // (TextOutW in this bitmap font is passed on as TextOutA.)
    assert_eq!((shown[0].0.as_slice(), shown[1].0.as_slice()), (&b":Hi"[..], &b":Hi"[..]));
    assert_eq!(shown[2].0, b":\0H\0i\0");
    assert!(shown[1].1.iter().any(|&b| b != 0) && shown[2].1.iter().any(|&b| b != 0), "the cells: {shown:?}");
}

#[test]
fn a_debug_string_above_4_gib_reaches_the_handlers() {
    // The vectored handler's EXCEPTION_RECORD: DBG_PRINTEXCEPTION_C with
    // the length and the string's own address; the wide one first for W.
    const HANDLER: u64 = 0x0040_1000;
    for (name, code) in [("OutputDebugStringA", 0x4001_0006u32), ("OutputDebugStringW", 0x4001_000A)] {
        let length = low_and_high(|p, base| {
            let text = if name.ends_with('W') { p.wide(base, "Hello") } else { p.put(base, b"Hello\0") };
            p.call("KERNEL32.dll", "AddVectoredExceptionHandler", &[1, HANDLER]);
            p.m.peeks = vec![(HANDLER, 0, Some(0), 0x40)];
            p.call("KERNEL32.dll", name, &[text]);
            let record = p.m.seen.first().unwrap_or_else(|| panic!("{name} raised")).2.clone();
            assert_eq!(record[..4], code.to_le_bytes(), "{name}");
            let information = |i: usize| u64::from_le_bytes(record[0x20 + 8 * i..0x28 + 8 * i].try_into().unwrap());
            assert_eq!(information(1), text, "{name}: the program's string");
            information(0)
        });
        assert_eq!(length, 6, "{name}: with its NUL");
    }
}
