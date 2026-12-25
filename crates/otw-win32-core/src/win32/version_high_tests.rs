//! VERSION.DLL's language names and installer helpers take a 64-bit
//! program's pointers whole (#2028): VerLanguageName wrote the name at the
//! buffer's low half (one whose low half is 0 was none), VerInstallFileA
//! and VerFindFileA read their names and wrote their folders and lengths
//! there. Every pointer is at 0x8_0000_0000 or above; nothing lands in
//! the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::nt6::testing::High;

const HEAP: u64 = 0x8_0000_0000;

/// `name` called as a 64-bit program calls it: the narrow arguments, the
/// whole ones in flight.
fn call(ctx: &ApiContext, m: &mut High, name: &str, whole: &[u64]) -> u32 {
    let narrow: Vec<u32> = whole.iter().map(|&value| value as u32).collect();
    crate::win32::x64::as_call(ctx, whole, || dispatch(ctx, m, name, &narrow)).unwrap_or_else(|| panic!("{name} not handled")).value
}

fn put(m: &mut High, at: u64, text: &str) -> u64 {
    m.write_bytes_at(at, &[text.as_bytes(), b"\0"].concat()).unwrap();
    at
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn language_names_and_installer_folders_are_written_whole() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let expected = language_name(0x0409);
    let buffer = HEAP;
    assert_eq!(call(&ctx, &mut m, "VerLanguageNameW", &[0x0409, buffer, 64]), expected.len() as u32);
    assert_eq!(String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(&mut m, buffer)), expected);
    assert_eq!(call(&ctx, &mut m, "VerLanguageNameA", &[0x0409, buffer + 0x100, 64]), expected.len() as u32);
    assert_eq!(crate::win32::read_cstr_at(&mut m, buffer + 0x100), expected.as_bytes());
    // VerFindFileA(flags, file, Windows dir, application dir, &current,
    // &its length, &destination, &its length): an unshared file belongs
    // in the application's folder.
    let (file, app) = (put(&mut m, HEAP + 0x200, "otw2028.dll"), put(&mut m, HEAP + 0x300, "C:\\Apps2028"));
    let (current, current_length, destination, destination_length) = (HEAP + 0x400, HEAP + 0x500, HEAP + 0x600, HEAP + 0x700);
    m.write_u32_at(current_length, 64).unwrap();
    m.write_u32_at(destination_length, 64).unwrap();
    call(&ctx, &mut m, "VerFindFileA", &[0, file, 0, app, current, current_length, destination, destination_length]);
    assert_eq!(crate::win32::read_cstr_at(&mut m, destination), b"C:\\Apps2028");
    assert_eq!(m.read_u32_at(destination_length), Some(12));
    assert_eq!(m.read_u32_at(current_length), Some(1), "no file anywhere: an empty folder");
    // VerInstallFileA of a file that is not there: its temporary
    // name's length out written whole.
    let length = HEAP + 0x800;
    m.write_u32_at(length, 7).unwrap();
    let args = [0, file, file, app, app, app, HEAP + 0x900, length];
    assert_ne!(call(&ctx, &mut m, "VerInstallFileA", &args), 0, "not installed");
    assert_eq!(m.read_u32_at(length), Some(0));
    low_half_untouched(&m);
}
