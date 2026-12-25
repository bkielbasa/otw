//! The W functions of `native.rs` take a 64-bit program's pointers whole
//! (#2028): FindWindowEx's class and title, SHGetNameFromIDList's ID list
//! above 4 GiB (the 64-bit MSYS2 runtime's heap at 0x8_0000_0000, whose
//! low half is 0) are read there, a class name whose low half is under
//! 0x10000 is no atom, and a block above 4 GiB given to a free function
//! is no block of OTW's heap: the one at its low half stays.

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

fn wide(m: &mut High, at: u64, text: &str) -> u64 {
    let units: Vec<u16> = text.encode_utf16().collect();
    unicode::write_wide_at(m, at, &units, true);
    at
}

fn ansi(m: &mut High, at: u64, text: &str) -> u64 {
    let mut bytes = text.as_bytes().to_vec();
    bytes.push(0);
    m.write_bytes_at(at, &bytes).unwrap();
    at
}

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, High::new())
}

#[test]
fn find_window_ex_reads_its_class_and_title_above_4_gib() {
    let (ctx, mut m) = x64();
    let class = ansi(&mut m, HEAP + 0x40, "OtwFind2028");
    let wndclass = HEAP + 0x1000;
    m.write_bytes_at(wndclass, &[0; 72]).unwrap();
    m.write_u64_at(wndclass + 8, 0x40_1000).unwrap();
    m.write_u64_at(wndclass + 64, class).unwrap();
    assert!(call(&ctx, &mut m, "USER32.dll", "RegisterClassA", &[wndclass]) >= 0xC000);
    let title = ansi(&mut m, HEAP + 0x1_0000_0000, "Found");
    // (The window's procedure answers WM_NCCREATE with TRUE.)
    m.low.result = 1;
    let window = call(&ctx, &mut m, "USER32.dll", "CreateWindowExA", &[0, class, title, 0, 0, 0, 100, 100, 0, 0, 0, 0]);
    assert_ne!(window, 0);
    // The class's name at 0x8_0000_0040 (low half 0x40, no atom), the
    // title above 4 GiB, in both forms.
    assert_eq!(call(&ctx, &mut m, "USER32.dll", "FindWindowExA", &[0, 0, class, title]), window);
    let class_w = wide(&mut m, HEAP + 0x80, "OtwFind2028");
    let title_w = wide(&mut m, HEAP + 0x2_0000_0000, "Found");
    assert_eq!(call(&ctx, &mut m, "USER32.dll", "FindWindowExW", &[0, 0, class_w, title_w]), window);
    let other = wide(&mut m, HEAP + 0x3_0000_0000, "Lost");
    assert_eq!(call(&ctx, &mut m, "USER32.dll", "FindWindowExW", &[0, 0, class_w, other]), 0);
}

#[test]
fn sh_get_name_from_id_list_reads_a_list_above_4_gib() {
    let (ctx, mut m) = x64();
    // The empty list (the desktop) at 0x8_0000_0000: its low half is 0,
    // which would be no list at all.
    m.write_bytes_at(HEAP, &[0, 0]).unwrap();
    let out = HEAP + 0x1_0000_0000;
    // SIGDN_FILESYSPATH.
    assert_eq!(call(&ctx, &mut m, "SHELL32.dll", "SHGetNameFromIDList", &[HEAP, 0x8005_8000, out]), 0);
    let name = m.read_u64_at(out).unwrap();
    assert_ne!(name, 0);
    let text = String::from_utf16_lossy(&unicode::read_wstr_at(&mut m, name));
    assert!(text.ends_with("Desktop"), "{text}");
}

#[test]
fn freeing_a_block_above_4_gib_leaves_the_block_at_its_low_half() {
    let (ctx, mut m) = x64();
    let block = call(&ctx, &mut m, "KERNEL32.dll", "GetEnvironmentStringsW", &[]) as u32;
    assert_ne!(block, 0);
    assert_eq!(call(&ctx, &mut m, "KERNEL32.dll", "FreeEnvironmentStringsW", &[HEAP | u64::from(block)]), 1);
    assert!(ctx.shared.borrow().heap.size_of(block).is_some(), "the block at the low half was freed");
    assert_eq!(call(&ctx, &mut m, "KERNEL32.dll", "FreeEnvironmentStringsW", &[u64::from(block)]), 1);
    assert!(ctx.shared.borrow().heap.size_of(block).is_none());
    for name in ["ILFree", "SHFree"] {
        let list = ctx.shared.borrow_mut().heap.alloc(16).unwrap();
        call(&ctx, &mut m, "SHELL32.dll", name, &[HEAP | u64::from(list)]);
        assert!(ctx.shared.borrow().heap.size_of(list).is_some(), "{name} freed the block at the low half");
        call(&ctx, &mut m, "SHELL32.dll", name, &[u64::from(list)]);
        assert!(ctx.shared.borrow().heap.size_of(list).is_none(), "{name}");
    }
}
