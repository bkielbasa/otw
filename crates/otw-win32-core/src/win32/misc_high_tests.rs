//! The KERNEL32, ADVAPI32, USER32 and GDI32 calls of `misc` of a 64-bit
//! program whose structures, strings and outs are above 4 GiB (#2028):
//! read and written at their whole addresses, pointers handed back whole,
//! and nothing written in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, High::new())
}

fn call(ctx: &ApiContext, m: &mut High, dll: &str, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, dll, &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(|u| u.to_le_bytes()).collect()
}

/// KERNEL32's and ADVAPI32's: MEMORYSTATUS, a FILETIME to DOS date and
/// time, the computer's name and its length, an absolute security
/// descriptor and its DACL (a pointer at 32, whole), the environment
/// expanded, SYSTEM_INFO with its 64-bit processor mask, and an
/// HCRYPTPROV out of 8 bytes.
#[test]
fn kernel_and_advapi_outs_above_4_gib_are_whole() {
    let (ctx, mut m) = x64();
    let status = HEAP;
    assert_eq!(call(&ctx, &mut m, "KERNEL32.dll", "GlobalMemoryStatus", &[status]), 0);
    assert_eq!(m.read_u32_at(status), Some(32));
    // 2000-01-01 00:00:00 UTC as a FILETIME.
    let filetime = HEAP + 0x40;
    m.write_bytes_at(filetime, &125_911_584_000_000_000u64.to_le_bytes()).unwrap();
    let (date, time) = (HEAP + 0x50, HEAP + 0x54);
    m.write_u32_at(time, 0xFFFF_FFFF).unwrap();
    assert_eq!(call(&ctx, &mut m, "KERNEL32.dll", "FileTimeToDosDateTime", &[filetime, date, time]), 1);
    assert_eq!(m.read_bytes_at(date, 2), Some(((20u16 << 9) | (1 << 5) | 1).to_le_bytes().to_vec()));
    assert_eq!(m.read_bytes_at(time, 2), Some(vec![0, 0]));
    let (buffer, size) = (HEAP + 0x100, HEAP + 0x180);
    m.write_u32_at(size, 64).unwrap();
    assert_eq!(call(&ctx, &mut m, "KERNEL32.dll", "GetComputerNameA", &[buffer, size]), 1);
    let name = crate::win32::netcfg::computer_name();
    assert_eq!(m.read_u32_at(size), Some(name.len() as u32));
    assert_eq!(crate::win32::read_cstr_at(&mut m, buffer), name.as_bytes());
    // A descriptor (40 bytes with 8-byte pointers) and a DACL above 4 GiB.
    let (descriptor, dacl) = (HEAP + 0x200, HEAP + 0x1_0000_0300);
    assert_eq!(call(&ctx, &mut m, "ADVAPI32.dll", "InitializeSecurityDescriptor", &[descriptor, 1]), 1);
    assert_eq!(call(&ctx, &mut m, "ADVAPI32.dll", "SetSecurityDescriptorDacl", &[descriptor, 1, dacl, 0]), 1);
    assert_eq!(m.read_bytes_at(descriptor, 4), Some(vec![1, 0, 4, 0]), "SE_DACL_PRESENT");
    assert_eq!(m.read_u64_at(descriptor + 32), Some(dacl), "the DACL's address whole");
    // %SystemRoot% expanded into a buffer up there.
    let (source, out) = (HEAP + 0x300, HEAP + 0x400);
    m.write_bytes_at(source, &wide("%SystemRoot%\0")).unwrap();
    let needed = call(&ctx, &mut m, "KERNEL32.dll", "ExpandEnvironmentStringsW", &[source, out, 128]);
    assert!(needed > 2, "{needed}");
    let expanded = crate::win32::unicode::read_wstr_at(&mut m, out);
    assert!(!expanded.is_empty() && expanded[0] != u16::from(b'%'), "{:?}", String::from_utf16_lossy(&expanded));
    // SYSTEM_INFO: an x64 processor (9), its page size at 4.
    let info = HEAP + 0x500;
    call(&ctx, &mut m, "KERNEL32.dll", "GetSystemInfo", &[info]);
    assert_eq!(m.read_bytes_at(info, 2), Some(vec![9, 0]));
    assert_eq!(m.read_u32_at(info + 4), Some(0x1000));
    assert_ne!(m.read_u64_at(info + 24), Some(0), "the processor mask");
    // CryptAcquireContextA's HCRYPTPROV: all of a ULONG_PTR cleared.
    let provider = HEAP + 0x600;
    m.write_u64_at(provider, u64::MAX).unwrap();
    assert_eq!(call(&ctx, &mut m, "ADVAPI32.dll", "CryptAcquireContextA", &[provider, 0, 0, 1, 0]), 0);
    assert_eq!(m.read_u64_at(provider), Some(0));
    low_half_untouched(&m);
}

/// USER32's and GDI32's: CharNextExA and CharPrevExA hand their pointers
/// back whole, ToUnicode reads the key state and writes the character
/// there, OemToCharW and CharToOemW, a BITMAP of a 64-bit program's
/// layout (bmBits at 24) made by CreateBitmapIndirect, CHARSETINFO.
#[test]
fn user_and_gdi_calls_above_4_gib_are_whole() {
    let (ctx, mut m) = x64();
    let s = HEAP + 0x10;
    m.write_bytes_at(s, b"ab\0").unwrap();
    assert_eq!(call(&ctx, &mut m, "USER32.dll", "CharNextExA", &[0, s, 0]), s + 1);
    assert_eq!(call(&ctx, &mut m, "USER32.dll", "CharNextExA", &[0, s + 2, 0]), s + 2);
    assert_eq!(call(&ctx, &mut m, "USER32.dll", "CharPrevExA", &[0, s, s + 2, 0]), s + 1);
    // 'A' with no key held: "a".
    let (state, out) = (HEAP + 0x100, HEAP + 0x300);
    m.write_bytes_at(state, &[0u8; 256]).unwrap();
    assert_eq!(call(&ctx, &mut m, "USER32.dll", "ToUnicode", &[0x41, 0x1E, state, out, 4, 0]), 1);
    assert_eq!(m.read_bytes_at(out, 4), Some(wide("a\0")));
    let (oem, back) = (HEAP + 0x400, HEAP + 0x440);
    m.write_bytes_at(oem, b"OK\0").unwrap();
    assert_eq!(call(&ctx, &mut m, "USER32.dll", "OemToCharW", &[oem, back]), 1);
    assert_eq!(m.read_bytes_at(back, 6), Some(wide("OK\0")));
    assert_eq!(call(&ctx, &mut m, "USER32.dll", "CharToOemW", &[back, oem + 8]), 1);
    assert_eq!(crate::win32::read_cstr_at(&mut m, oem + 8), b"OK");
    // An 8x1 1-bit bitmap whose one row of bits (one set pixel) is above
    // 4 GiB; GetPixel shows it was read from there.
    let (bitmap, bits) = (HEAP + 0x500, HEAP + 0x1_0000_0600);
    m.write_bytes_at(bits, &[0x80, 0]).unwrap();
    let mut header = Vec::new();
    for v in [0u32, 8, 1, 2] {
        header.extend_from_slice(&v.to_le_bytes());
    }
    header.extend_from_slice(&1u16.to_le_bytes());
    header.extend_from_slice(&1u16.to_le_bytes());
    header.extend_from_slice(&[0xEE; 4]); // padding: not the bits
    header.extend_from_slice(&bits.to_le_bytes());
    m.write_bytes_at(bitmap, &header).unwrap();
    let handle = call(&ctx, &mut m, "GDI32.dll", "CreateBitmapIndirect", &[bitmap]);
    assert_ne!(handle, 0);
    let dc = call(&ctx, &mut m, "GDI32.dll", "CreateCompatibleDC", &[0]);
    call(&ctx, &mut m, "GDI32.dll", "SelectObject", &[dc, handle]);
    let (first, second) = (call(&ctx, &mut m, "GDI32.dll", "GetPixel", &[dc, 0, 0]), call(&ctx, &mut m, "GDI32.dll", "GetPixel", &[dc, 1, 0]));
    assert_ne!(first, second, "the bits read at bmBits whole");
    let charset = HEAP + 0x700;
    assert_eq!(call(&ctx, &mut m, "GDI32.dll", "TranslateCharsetInfo", &[0, charset, 1]), 1);
    assert_eq!(m.read_u32_at(charset + 4), Some(1252));
    low_half_untouched(&m);
}

/// Round 16c: QueryDosDeviceW reads the name and writes the target at
/// their whole addresses; EnumDisplayMonitors calls a callback above
/// 4 GiB with the program's data whole.
#[test]
fn dos_devices_and_monitor_callbacks_above_4_gib_are_whole() {
    let (ctx, mut m) = x64();
    let (name, target) = (HEAP + 0x1_0000_0000, HEAP + 0x100);
    m.write_bytes_at(name, &[wide("C:").as_slice(), &[0, 0]].concat()).unwrap();
    let units = call(&ctx, &mut m, "KERNEL32.dll", "QueryDosDeviceW", &[name, target, 64]);
    assert!(units > 2, "a target and its two NULs");
    let written = crate::win32::unicode::read_wstr_at(&mut m, target);
    assert!(String::from_utf16_lossy(&written).starts_with("\\Device\\"), "{written:x?}");
    let (callback, data) = (0x8_4000_1000u64, 0x8_1234_5678u64);
    m.low.result = 1;
    assert_eq!(call(&ctx, &mut m, "USER32.dll", "EnumDisplayMonitors", &[0, 0, callback, data]), 1);
    // (The callback reached through x64's thunk for it.)
    let (_, args) = m.low.calls.last().cloned().expect("the callback called");
    assert_eq!((args[0], args[3]), (0x0001_0001, data));
    low_half_untouched(&m);
}

/// GetSystemInfo of a 64-bit program: its SYSTEM_INFO at the whole
/// address, with the highest address of a 64-bit process (#1983).
#[test]
fn system_info_of_a_64_bit_program_is_whole_and_at_its_whole_address() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let info = 0x1984_000d_8000u64;
    for name in ["GetSystemInfo", "GetNativeSystemInfo"] {
        let _ = m.write_bytes_at(info, &[0xAA; 0x40]);
        SystemCalls::call(&ctx, &mut m, "KERNEL32.dll", &ImportName::ByName(name.into()), &Args::new(vec![info], true), 0).expect(name);
        // As Windows gives a 64-bit program (testdata/arch1339-windows.txt):
        // dwPageSize 4096, lpMinimumApplicationAddress 0x10000,
        // lpMaximumApplicationAddress 0x7FFFFFFEFFFF, dwAllocationGranularity
        // 65536; SYSTEM_INFO is 48 bytes.
        assert_eq!(m.read_u32_at(info + 4), Some(0x1000), "{name}");
        assert_eq!(m.read_u64_at(info + 8), Some(0x1_0000), "{name}");
        assert_eq!(m.read_u64_at(info + 16), Some(0x7FFF_FFFE_FFFF), "{name}");
        assert_eq!(m.read_u32_at(info + 40), Some(0x1_0000), "{name}");
        assert_eq!(m.read_bytes_at(info + 48, 1), Some(vec![0xAA]), "{name}: nothing past it");
    }
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// libuv's text of a failed `dlopen` (#2302): FormatMessageA with
/// FORMAT_MESSAGE_ALLOCATE_BUFFER, FROM_SYSTEM and IGNORE_INSERTS, its
/// out pointer a field of a heap block above 4 GiB. The pointer went to
/// the address's low half, which in VS Code was the program's own code
/// (two of its instructions overwritten, the V8 garbage collector then
/// ran them). It is written where the program said, 8 bytes of it, and
/// nothing at the low half; FormatMessageW's the same.
#[test]
fn format_message_gives_its_allocated_text_through_a_pointer_above_4_gib() {
    let (ctx, mut m) = x64();
    // (Its low half: an address in Code.exe's .text.)
    let field = 0x109C_0046_7CC8u64;
    for (name, wide) in [("FormatMessageA", false), ("FormatMessageW", true)] {
        m.write_u64_at(field, 0xAAAA_AAAA_AAAA_AAAA).unwrap();
        let length = call(&ctx, &mut m, "KERNEL32.dll", name, &[0x1300, 0, 0x7E, 0x409, field, 0, 0]);
        let block = m.read_u64_at(field).unwrap();
        assert!(block != 0 && block >> 32 == 0, "{name}: a whole pointer to the text, {block:#x}");
        let text = if wide { crate::win32::unicode::read_wstr_at(&mut m, block) } else { crate::win32::read_cstr_at(&mut m, block).into_iter().map(u16::from).collect() };
        assert_eq!(text.len() as u64, length, "{name}");
        assert!(length > 2 && text.ends_with(&[13, 10]), "{name}: {:?}", String::from_utf16_lossy(&text));
        assert!(!m.low.memory.0.contains_key(&0x0046_7CC8), "{name}: nothing at the address's low half");
    }
}

/// FormatMessage's string, buffer and arguments above 4 GiB (#2302): the
/// pattern read and the text written at their whole addresses, the
/// arguments' slots 8 bytes each in a 64-bit program (an array, and a
/// va_list through its pointer), a string argument read where it is.
#[test]
fn format_message_reads_its_string_and_arguments_and_writes_its_buffer_above_4_gib() {
    let (ctx, mut m) = x64();
    let (pattern, buffer, slots, list, first, third) = (HEAP + 0x1000, HEAP + 0x2000, HEAP + 0x3000, HEAP + 0x3100, HEAP + 0x1_0000_4000, HEAP + 0x1_0000_5000);
    m.write_u64_at(slots, first).unwrap();
    m.write_u64_at(slots + 8, 7).unwrap();
    m.write_u64_at(slots + 16, third).unwrap();
    m.write_u64_at(list, slots).unwrap();
    for (name, is_wide) in [("FormatMessageA", false), ("FormatMessageW", true)] {
        let text = |s: &str| if is_wide { wide(s) } else { s.as_bytes().to_vec() };
        m.write_bytes_at(pattern, &text("%1 has %2!d! of %3\0")).unwrap();
        m.write_bytes_at(first, &text("disk\0")).unwrap();
        m.write_bytes_at(third, &text("nine\0")).unwrap();
        // FROM_STRING with ARGUMENT_ARRAY, then with a va_list.
        for (flags, arguments) in [(0x2400u64, slots), (0x400, list)] {
            m.write_bytes_at(buffer, &[0xAA; 64]).unwrap();
            let length = call(&ctx, &mut m, "KERNEL32.dll", name, &[flags, pattern, 0, 0, buffer, 32, arguments]);
            let got = if is_wide { String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(&mut m, buffer)) } else { String::from_utf8_lossy(&crate::win32::read_cstr_at(&mut m, buffer)).into_owned() };
            assert_eq!((got.as_str(), length), ("disk has 7 of nine", 18), "{name} {flags:#x}");
        }
        // Too small a buffer: ERROR_INSUFFICIENT_BUFFER, nothing written.
        m.write_bytes_at(buffer, &[0xAA; 64]).unwrap();
        assert_eq!(call(&ctx, &mut m, "KERNEL32.dll", name, &[0x2400, pattern, 0, 0, buffer, 8, slots]), 0, "{name}");
        assert_eq!(ctx.shared.borrow().last_error, 122, "{name}");
        assert_eq!(m.read_bytes_at(buffer, 2), Some(vec![0xAA; 2]), "{name}");
    }
    low_half_untouched(&m);
}
