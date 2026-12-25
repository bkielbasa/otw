//! SHELL32's small functions take a 64-bit program's pointers whole
//! (#2028): DoEnvironmentSubst read and wrote its text at the low half,
//! IsLFNDrive read its path there (one whose low half is 0 was none), and
//! SHGetFolderLocation handed its item list's out on cut. Every pointer
//! is at 0x8_0000_0000 or above; nothing lands in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, unicode, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;

fn call(ctx: &ApiContext, m: &mut High, dll: &str, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, dll, &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn put(m: &mut High, at: u64, text: &str) -> u64 {
    unicode::write_wide_at(m, at, &text.encode_utf16().collect::<Vec<_>>(), true);
    at
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn environment_texts_drives_and_folder_items_are_whole() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let (name, value) = (put(&mut m, HEAP + 0x100, "OTW2028SUBST"), put(&mut m, HEAP + 0x200, "plugins"));
    assert_eq!(call(&ctx, &mut m, "KERNEL32.dll", "SetEnvironmentVariableW", &[name, value]), 1);
    // The text at the heap's start, its low half 0.
    let text = put(&mut m, HEAP, "%OTW2028SUBST%\\x");
    assert_eq!(call(&ctx, &mut m, "SHELL32.dll", "DoEnvironmentSubstW", &[text, 64]), 10 | 1 << 16);
    assert_eq!(String::from_utf16_lossy(&unicode::read_wstr_at(&mut m, text)), "plugins\\x");
    m.write_bytes_at(HEAP + 0x300, b"%OTW2028SUBST%\0").unwrap();
    assert_eq!(call(&ctx, &mut m, "SHELL32.dll", "DoEnvironmentSubstA", &[HEAP + 0x300, 64]), 8 | 1 << 16);
    assert_eq!(crate::win32::read_cstr_at(&mut m, HEAP + 0x300), b"plugins");
    // A path whose low half is 0 is a path: as the same one elsewhere.
    let path = put(&mut m, HEAP + 0x1_0000_0000, "C:\\Windows");
    let elsewhere = put(&mut m, HEAP + 0x400, "C:\\Windows");
    assert_eq!(call(&ctx, &mut m, "SHELL32.dll", "IsLFNDriveW", &[path]), call(&ctx, &mut m, "SHELL32.dll", "IsLFNDriveW", &[elsewhere]));
    // SHGetFolderLocation(window, CSIDL_PERSONAL | CSIDL_FLAG_CREATE, token, 0, &item list).
    let out = HEAP + 0x500;
    m.write_u64_at(out, u64::MAX).unwrap();
    assert_eq!(call(&ctx, &mut m, "SHELL32.dll", "SHGetFolderLocation", &[0, 0x8005, 0, 0, out]), 0);
    let list = m.read_u64_at(out).unwrap();
    assert!(list != 0 && list != u64::MAX, "the item list's pointer, written whole: {list:#x}");
    low_half_untouched(&m);
}
