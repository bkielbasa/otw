//! The UCRT calls GIMP 3 makes that OTW lacked or stubbed wrongly (#2146),
//! against what Windows answered (`testdata/crt2146-windows.txt`, the
//! 64-bit run of `crt2146.c`; the 32-bit run printed the same): 64-bit
//! callers with their pointers above 4 GiB, and 32-bit callers.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::kernel::memory::FullRegisters;
use crate::win32::nt6::testing::{High, Sparse};

const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/crt2146-windows.txt");

/// Above 4 GiB, its low half 0 (the MSYS2 runtime's heaps).
const AT: u64 = 0x8_0000_0000;

fn windows(prefix: &str) -> impl Iterator<Item = &'static str> + '_ {
    WINDOWS.lines().filter_map(move |line| line.strip_prefix(prefix))
}

fn run(ctx: &ApiContext, m: &mut dyn GuestMemory, name: &str, args: &[u64]) -> u64 {
    let outcome = call(ctx, m, name, args).unwrap_or_else(|| panic!("{name} not handled"));
    let value = outcome.wide.unwrap_or(u64::from(outcome.value));
    if m.ptr_size() == 4 {
        value & 0xFFFF_FFFF
    } else {
        value
    }
}

/// `(size_t)-1` and `-2` as the caller sees them.
fn minus(m: &dyn GuestMemory, n: u64) -> u64 {
    if m.ptr_size() == 4 { (u64::from(u32::MAX) + 1 - n) & 0xFFFF_FFFF } else { 0u64.wrapping_sub(n) }
}

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, High::new())
}

/// The memories a call is tested in, and where their data goes: a
/// 64-bit program's above 4 GiB, a 32-bit one's.
fn both(mut test: impl FnMut(&ApiContext, &mut dyn GuestMemory, u64)) {
    let (ctx, mut high) = x64();
    test(&ctx, &mut high, AT);
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| high.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
    let ctx = ApiContext::default();
    let mut low = Sparse::new(4);
    test(&ctx, &mut low, 0x7000_0000);
}

fn errno(ctx: &ApiContext, m: &mut dyn GuestMemory) -> u32 {
    let block = errno_block(ctx, m);
    m.read_u32(block).unwrap_or(0)
}

fn put(m: &mut dyn GuestMemory, at: u64, text: &[u8]) -> u64 {
    let _ = m.write_bytes_at(at, &[text, &[0]].concat());
    at
}

fn put_wide(m: &mut dyn GuestMemory, at: u64, text: &str) -> u64 {
    unicode::write_wide_at(m, at, &text.encode_utf16().collect::<Vec<_>>(), true);
    at
}

fn set_locale(ctx: &ApiContext, m: &mut dyn GuestMemory, at: u64, name: &str) {
    let name = put(m, at, name.as_bytes());
    assert_ne!(run(ctx, m, "setlocale", &[0, name]), 0, "setlocale {:?}", String::from_utf8_lossy(&cstr(m, name)));
}

// ── iswctype ──

/// Every character the probe asked about has the classes Windows gave
/// it, in each of the three locales.
#[test]
fn iswctype_gives_the_classes_windows_gives() {
    let mut checked = 0;
    for tag in ["isw-C ", "isw-user ", "isw-utf8 "] {
        for line in windows(tag).filter(|l| !l.starts_with("mixed")) {
            let (unit, class) = line.split_once(' ').unwrap();
            let (unit, class) = (u16::from_str_radix(unit, 16).unwrap(), u16::from_str_radix(class, 16).unwrap());
            assert_eq!(wctype::classes(unit), class, "U+{unit:04X}: {class:03X} on Windows");
            checked += 1;
        }
    }
    assert_eq!(checked, 3 * 96);
}

/// The call gives the class bits of the mask the character has ("A"
/// with _UPPER | _LOWER | _ALPHA: 0x101), 0 for a mask of 0; the high
/// half of a wint_t argument is not looked at.
#[test]
fn iswctype_gives_the_bits_of_the_mask() {
    assert_eq!(windows("isw-C mixed ").next(), Some("A:0x103=257 5:0x103=0 space:0x48=72 tab:0x40=0 A:0=0 e9:0x8000=0"));
    let (ctx, mut m) = x64();
    for (c, mask, expected) in [('A', 0x103, 0x101), ('5', 0x103, 0), (' ', 0x48, 0x48), ('\t', 0x40, 0), ('A', 0, 0), ('\u{e9}', 0x8000, 0)] {
        assert_eq!(run(&ctx, &mut m, "iswctype", &[c as u64, mask]), expected, "{c:?} {mask:#x}");
        assert_eq!(run(&ctx, &mut m, "_iswctype_l", &[c as u64, mask, 0]), expected);
    }
    assert_eq!(run(&ctx, &mut m, "iswctype", &[0xFFFF_0041, 0x1]), 1);
    assert_eq!(arg_count("iswctype"), Some(2));
}

/// The decimal digits and punctuation of the scripts Windows' table has,
/// and none of the symbols, marks or private and surrogate units.
#[test]
fn iswctype_knows_other_scripts_digits_and_punctuation() {
    use wctype::*;
    for unit in [0x0660, 0x0669, 0x0966, 0x0E50, 0x1040, 0xA620] {
        assert_eq!(classes(unit), DIGIT, "U+{unit:04X}");
    }
    for unit in [0x2010, 0x2026, 0x3001, 0x300C, 0xFF01, 0x060C, 0x0964] {
        assert_eq!(classes(unit), PUNCT, "U+{unit:04X}");
    }
    for unit in [0x2190, 0x20AC, 0x0301, 0xE000, 0xD800, 0x24B6] {
        assert_eq!(classes(unit), 0, "U+{unit:04X}");
    }
    assert_eq!(classes(0x01C5), ALPHA | UPPER | LOWER, "a titlecase letter");
    assert_eq!(classes(0x2160), ALPHA, "a Roman numeral");
}

// ── mbrtowc, wcrtomb ──

/// Each line `mbrtowc HEX n=N ret=R out=XXXX errno=E sinit=S` of a
/// locale replayed with a fresh state.
fn replay_mbrtowc(ctx: &ApiContext, m: &mut dyn GuestMemory, at: u64, tag: &str) -> usize {
    let mut replayed = 0;
    for line in windows(&format!("mbr-{tag} mbrtowc ")) {
        let field = |key: &str| line.split(' ').find_map(|f| f.strip_prefix(key)).unwrap();
        let bytes: Vec<u8> = (0..line.split(' ').next().unwrap().len() / 2).map(|i| u8::from_str_radix(&line[2 * i..2 * i + 2], 16).unwrap()).collect();
        let (n, ret): (u64, i64) = (field("n=").parse().unwrap(), field("ret=").parse().unwrap());
        let (source, out, state) = (at + 0x100, at + 0x200, at + 0x300);
        let _ = m.write_bytes_at(source, &bytes);
        let _ = m.write_bytes_at(out, &0x1234u16.to_le_bytes());
        let _ = m.write_bytes_at(state, &[0; 8]);
        set_errno(ctx, m, 0);
        let got = run(ctx, m, "mbrtowc", &[out, source, n, state]);
        let expected = if ret < 0 { minus(m, (-ret) as u64) } else { ret as u64 };
        assert_eq!(got, expected, "{tag}: {line}");
        let unit = u16::from_le_bytes(m.read_bytes_at(out, 2).unwrap().try_into().unwrap());
        assert_eq!(format!("{unit:04X}"), field("out="), "{tag}: {line}");
        assert_eq!(errno(ctx, m).to_string(), field("errno="), "{tag}: {line}");
        assert_eq!(run(ctx, m, "mbsinit", &[state]).to_string(), field("sinit="), "{tag}: {line}");
        replayed += 1;
    }
    replayed
}

#[test]
fn mbrtowc_converts_as_windows_in_each_locale() {
    both(|ctx, m, at| {
        assert_eq!(replay_mbrtowc(ctx, m, at, "C"), 10);
        set_locale(ctx, m, at + 0x800, ".1252");
        assert_eq!(replay_mbrtowc(ctx, m, at, "user"), 10);
        set_locale(ctx, m, at + 0x800, ".UTF-8");
        assert_eq!(replay_mbrtowc(ctx, m, at, "utf8"), 10);
    });
}

/// A character split over two calls: the first -2, its bytes kept in the
/// state, the second counts only its own bytes.
#[test]
fn mbrtowc_finishes_a_character_the_next_call_gives() {
    assert_eq!(windows("mbr-utf8 split ").collect::<Vec<_>>(), ["C3|A9 first=-2 second=1 out=00E9", "E282|AC first=-2 second=1 out=20AC"]);
    assert_eq!(windows("mbr-utf8 nulls ").next(), Some("dst=1 src=0"));
    assert_eq!(windows("mbr-utf8 zero-n ").next(), Some("ret=0 out=0000"));
    both(|ctx, m, at| {
        set_locale(ctx, m, at + 0x800, ".UTF-8");
        let (source, out, state) = (at + 0x100, at + 0x200, at + 0x300);
        put(m, source, b"\xE2\x82\xAC");
        assert_eq!(run(ctx, m, "mbrtowc", &[out, source, 2, state]), minus(m, 2));
        assert_eq!(run(ctx, m, "mbsinit", &[state]), 0, "a character pending");
        assert_eq!(run(ctx, m, "mbrtowc", &[out, source + 2, 1, state]), 1);
        assert_eq!(m.read_bytes_at(out, 2).unwrap(), [0xAC, 0x20]);
        assert_eq!(run(ctx, m, "mbsinit", &[state]), 1);
        // A NULL destination counts; a NULL string resets.
        put(m, source, b"A");
        assert_eq!(run(ctx, m, "mbrtowc", &[0, source, 1, state]), 1);
        assert_eq!(run(ctx, m, "mbrtowc", &[out, 0, 5, state]), 0);
        // No bytes to look at: 0, the character 0.
        let _ = m.write_bytes_at(out, &[0x34, 0x12]);
        assert_eq!(run(ctx, m, "mbrtowc", &[out, source, 0, state]), 0);
        assert_eq!(m.read_bytes_at(out, 2).unwrap(), [0, 0]);
        // No state: the function's own; mbrlen counts.
        put(m, source, b"AB");
        assert_eq!(run(ctx, m, "mbrtowc", &[out, source, 2, 0]), 1);
        put(m, source, b"\xC3\xA9");
        assert_eq!(run(ctx, m, "mbrlen", &[source, 2, 0]), 2);
        assert_eq!(run(ctx, m, "mbsinit", &[0]), 1, "no state is the first");
    });
}

/// Each line `wcrtomb XXXX ret=R out=HEX errno=E` (the buffer filled with
/// '#' first, five bytes shown).
fn replay_wcrtomb(ctx: &ApiContext, m: &mut dyn GuestMemory, at: u64, tag: &str) -> usize {
    let mut replayed = 0;
    for line in windows(&format!("mbr-{tag} wcrtomb ")).filter(|l| !l.starts_with("nulldst")) {
        let field = |key: &str| line.split(' ').find_map(|f| f.strip_prefix(key)).unwrap();
        let unit = u64::from_str_radix(line.split(' ').next().unwrap(), 16).unwrap();
        let ret: i64 = field("ret=").parse().unwrap();
        let (out, state) = (at + 0x200, at + 0x300);
        let _ = m.write_bytes_at(out, &[b'#'; 8]);
        let _ = m.write_bytes_at(state, &[0; 8]);
        set_errno(ctx, m, 0);
        let got = run(ctx, m, "wcrtomb", &[out, unit, state]);
        assert_eq!(got, if ret < 0 { minus(m, 1) } else { ret as u64 }, "{tag}: {line}");
        let shown: String = m.read_bytes_at(out, 5).unwrap().iter().map(|b| format!("{b:02X}")).collect();
        assert_eq!(shown, field("out="), "{tag}: {line}");
        assert_eq!(errno(ctx, m).to_string(), field("errno="), "{tag}: {line}");
        replayed += 1;
    }
    assert_eq!(windows(&format!("mbr-{tag} wcrtomb nulldst ")).next(), Some("ret=1"));
    assert_eq!(run(ctx, m, "wcrtomb", &[0, 0x41, 0]), 1);
    replayed
}

#[test]
fn wcrtomb_converts_as_windows_in_each_locale() {
    both(|ctx, m, at| {
        assert_eq!(replay_wcrtomb(ctx, m, at, "C"), 6);
        set_locale(ctx, m, at + 0x800, ".1252");
        assert_eq!(replay_wcrtomb(ctx, m, at, "user"), 6);
        set_locale(ctx, m, at + 0x800, ".UTF-8");
        assert_eq!(replay_wcrtomb(ctx, m, at, "utf8"), 6);
    });
}

// ── _dupenv_s ──

#[test]
fn dupenv_s_gives_a_copy_or_null() {
    let lines: Vec<_> = windows("dupenv ").collect();
    assert_eq!(lines, [
        "set ret=0 len=12 value=hello there",
        "lowercase ret=0 len=12 value=hello there",
        "empty ret=0 len=0 value=(null)",
        "missing ret=0 len=0 value=(null)",
        "nolength ret=0 value=hello there",
        "nobuffer ret=22 errno=22",
        "noname ret=22 errno=22 len=0 value=(null)",
    ]);
    assert_eq!(windows("wdupenv ").next(), Some("set ret=0 len=12 value=hello there"));
    both(|ctx, m, at| {
        crate::win32::env::set(ctx, "OTW2146", Some("hello there"));
        let (out, length) = (at, at + 0x10);
        let ptr = |m: &mut dyn GuestMemory, at: u64| m.read_ptr_at(at).unwrap();
        for name in ["OTW2146", "otw2146"] {
            let _ = m.write_ptr_at(out, 1);
            let _ = m.write_ptr_at(length, 77);
            let named = put(m, at + 0x100, name.as_bytes());
            assert_eq!(run(ctx, m, "_dupenv_s", &[out, length, named]), 0);
            let copy = ptr(m, out);
            assert_eq!((cstr(m, copy), ptr(m, length)), (b"hello there".to_vec(), 12), "{name}");
        }
        let _ = m.write_ptr_at(length, 77);
        let named = put_wide(m, at + 0x100, "OTW2146");
        assert_eq!(run(ctx, m, "_wdupenv_s", &[out, length, named]), 0);
        let copy = ptr(m, out);
        assert_eq!((String::from_utf16_lossy(&wstr(m, copy)), ptr(m, length)), ("hello there".to_string(), 12));
        // Not set: NULL and 0, success.
        let _ = m.write_ptr_at(out, 1);
        let _ = m.write_ptr_at(length, 77);
        let named = put(m, at + 0x100, b"OTW2146_MISSING");
        assert_eq!(run(ctx, m, "_dupenv_s", &[out, length, named]), 0);
        assert_eq!((ptr(m, out), ptr(m, length)), (0, 0));
        // No length: only the copy.
        let named = put(m, at + 0x100, b"OTW2146");
        assert_eq!(run(ctx, m, "_dupenv_s", &[out, 0, named]), 0);
        assert_ne!(ptr(m, out), 0);
        // No buffer, no name: EINVAL.
        assert_eq!(run(ctx, m, "_dupenv_s", &[0, length, at + 0x100]), 22);
        assert_eq!(errno(ctx, m), 22);
        let _ = m.write_ptr_at(out, 1);
        let _ = m.write_ptr_at(length, 77);
        assert_eq!(run(ctx, m, "_dupenv_s", &[out, length, 0]), 22);
        assert_eq!((ptr(m, out), ptr(m, length)), (0, 0));
    });
}

// ── _getdrive, _getcwd ──

#[test]
fn getdrive_and_getcwd_give_the_current_folder() {
    let lines: Vec<_> = windows("getcwd ").collect();
    assert_eq!(lines, [
        "buffer same=1 text=C:\\Windows",
        "small ret=null errno=34 buffer0=00",
        "exact11 ret=C:\\Windows errno=0",
        "exact10 ret=null errno=34",
        "null0 text=C:\\Windows size=11",
        "null100 text=C:\\Windows size=100",
        "null3 ret=C:\\Windows errno=0",
        "buffer0 ret=null errno=22",
        "root text=C:\\ drive=3",
    ]);
    assert_eq!(windows("drive after-chdir-c=").next(), Some("3"));
    both(|ctx, m, at| {
        ctx.shared.borrow_mut().current_dir = b"C:\\Windows".to_vec();
        assert_eq!(run(ctx, m, "_getdrive", &[]), 3);
        let buffer = at + 0x100;
        assert_eq!(run(ctx, m, "_getcwd", &[buffer, 300]), buffer);
        assert_eq!(cstr(m, buffer), b"C:\\Windows");
        let _ = m.write_bytes_at(buffer, &[b'#'; 16]);
        assert_eq!(run(ctx, m, "_getcwd", &[buffer, 5]), 0);
        assert_eq!((errno(ctx, m), m.read_bytes_at(buffer, 2).unwrap()), (34, vec![0, b'#']));
        assert_eq!(run(ctx, m, "_getcwd", &[buffer, 11]), buffer, "the text and its terminator fit");
        set_errno(ctx, m, 0);
        assert_eq!(run(ctx, m, "_getcwd", &[buffer, 10]), 0);
        assert_eq!(errno(ctx, m), 34);
        assert_eq!(run(ctx, m, "_getcwd", &[buffer, 0]), 0);
        assert_eq!(errno(ctx, m), 22);
        for size in [0, 3, 100] {
            let made = run(ctx, m, "_getcwd", &[0, size]);
            assert_ne!(made, 0);
            assert_eq!(cstr(m, made), b"C:\\Windows", "size {size}");
        }
        ctx.shared.borrow_mut().current_dir = b"C:\\".to_vec();
        assert_eq!(run(ctx, m, "_getcwd", &[buffer, 300]), buffer);
        assert_eq!(cstr(m, buffer), b"C:\\", "a root keeps its backslash");
        ctx.shared.borrow_mut().current_dir = b"D:\\a\\b\\".to_vec();
        assert_eq!(run(ctx, m, "_getdrive", &[]), 4);
        assert_eq!(run(ctx, m, "_getcwd", &[buffer, 300]), buffer);
        assert_eq!(cstr(m, buffer), b"D:\\a\\b");
    });
}

// ── _wfopen_s, _chmod ──

#[test]
fn wfopen_s_and_chmod_as_windows() {
    let lines: Vec<_> = windows("wfopen_s ").collect();
    assert_eq!(lines, [
        "create ret=0 file=set",
        "missing ret=2 file=null errno=2",
        "noname ret=22 file=null errno=22",
        "badmode ret=22 file=null errno=22",
        "nofile ret=22 errno=22",
    ]);
    let lines: Vec<_> = windows("chmod ").collect();
    assert_eq!(lines, [
        "read ret=0 errno=0 attrs=00000021",
        "readwrite ret=0 attrs=00000020",
        "zero ret=0 attrs=00000021",
        "missing ret=-1 errno=2 doserrno=2",
        "dir ret=0 attrs=00000011",
    ]);
    both(|ctx, m, at| {
        let drive = crate::win32::crt::TestDir::drive("crt2146");
        let host = drive.join("otw2146.txt");
        let (out, name, mode) = (at, at + 0x100, at + 0x200);
        let ptr = |m: &mut dyn GuestMemory| m.read_ptr_at(out).unwrap();
        put_wide(m, name, "C:\\otw2146.txt");
        put_wide(m, mode, "w");
        assert_eq!(run(ctx, m, "_wfopen_s", &[out, name, mode]), 0);
        let file = ptr(m);
        assert_ne!(file, 0);
        assert_eq!(run(ctx, m, "fclose", &[file]), 0);
        assert!(host.exists());
        let _ = m.write_ptr_at(out, 1);
        let missing = put_wide(m, at + 0x300, "C:\\otw2146-missing.txt");
        put_wide(m, mode, "r");
        assert_eq!(run(ctx, m, "_wfopen_s", &[out, missing, mode]), 2);
        assert_eq!(ptr(m), 0);
        let _ = m.write_ptr_at(out, 1);
        assert_eq!(run(ctx, m, "_wfopen_s", &[out, 0, mode]), 22);
        assert_eq!(ptr(m), 0);
        let _ = m.write_ptr_at(out, 1);
        put_wide(m, mode, "q");
        assert_eq!(run(ctx, m, "_wfopen_s", &[out, name, mode]), 22);
        assert_eq!(ptr(m), 0);
        assert_eq!(run(ctx, m, "_wfopen_s", &[0, name, mode]), 22);
        // _chmod: without _S_IWRITE (0x80) read-only; with it not.
        let narrow = put(m, at + 0x400, b"C:\\otw2146.txt");
        let read_only = || crate::win32::fileattr::of_path(&host).unwrap() & crate::win32::fileattr::READONLY != 0;
        assert_eq!(run(ctx, m, "_chmod", &[narrow, 0x100]), 0);
        assert!(read_only());
        assert_eq!(run(ctx, m, "_chmod", &[narrow, 0x180]), 0);
        assert!(!read_only());
        assert_eq!(run(ctx, m, "_chmod", &[narrow, 0]), 0);
        assert!(read_only());
        assert_eq!(run(ctx, m, "_chmod", &[narrow, 0x80]), 0);
        let missing = put(m, at + 0x500, b"C:\\otw2146-missing.txt");
        assert_eq!(run(ctx, m, "_chmod", &[missing, 0x100]), minus(m, 1));
        let block = errno_block(ctx, m);
        assert_eq!((m.read_u32(block), m.read_u32(block + 4)), (Some(2), Some(2)), "ENOENT, ERROR_FILE_NOT_FOUND");
    });
}

// ── setjmp, longjmp ──

/// A 64-bit thread whose registers a call reads and resumes with.
struct Thread {
    m: High,
    regs: FullRegisters,
    resumed: Option<FullRegisters>,
}

impl GuestMemory for Thread {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.m.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.m.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.m.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        self.m.read_bytes_at(va, len)
    }
    fn write_bytes_at(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        self.m.write_bytes_at(va, bytes)
    }
    fn full_registers(&mut self) -> Option<FullRegisters> {
        Some(self.regs.clone())
    }
    fn request_resume_full(&mut self, registers: FullRegisters) {
        self.resumed = Some(registers);
    }
}

/// `__intrinsic_setjmp(buffer, frame)` saves its caller's registers (the
/// stack pointer and return address as they are once it returns) in a
/// buffer above 4 GiB, and returns 0; `longjmp(buffer, value)` resumes
/// there with RAX the value (1 for 0).
#[test]
fn intrinsic_setjmp_and_longjmp_take_a_buffer_above_4_gib() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let stack = 0x6_0000_8000u64;
    let mut regs = FullRegisters::default();
    regs.gpr[4] = stack;
    regs.gpr[3] = 0xB0B0;
    regs.gpr[15] = 0xF15;
    regs.xmm[6] = [0x66; 16];
    let mut t = Thread { m: High::new(), regs, resumed: None };
    t.m.write_u64_at(stack, 0x1_4000_1234).unwrap();
    let buffer = AT + 0x400;
    for name in ["__intrinsic_setjmp", "_setjmp", "__intrinsic_setjmpex"] {
        assert_eq!(run(&ctx, &mut t, name, &[buffer, 0x6_0000_9000]), 0, "{name}");
        assert_eq!(t.m.read_u64_at(buffer), Some(0x6_0000_9000), "the frame");
        assert_eq!(t.m.read_u64_at(buffer + 0x10), Some(stack + 8), "the stack once it returns");
        assert_eq!(t.m.read_u64_at(buffer + 0x50), Some(0x1_4000_1234), "where it returns to");
    }
    t.regs = FullRegisters::default();
    assert_eq!(run(&ctx, &mut t, "longjmp", &[buffer, 0]), 0);
    let resumed = t.resumed.take().expect("resumed");
    assert_eq!((resumed.rip, resumed.gpr[0], resumed.gpr[3], resumed.gpr[4], resumed.gpr[15], resumed.xmm[6]), (0x1_4000_1234, 1, 0xB0B0, stack + 8, 0xF15, [0x66; 16]));
    run(&ctx, &mut t, "longjmp", &[buffer, 7]);
    assert_eq!(t.resumed.take().unwrap().gpr[0], 7);
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| t.m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}
