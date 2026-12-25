//! `xp_user`'s icon calls of a 64-bit program whose file names, arrays
//! and outs are above 4 GiB (#2085): ExtractIcon, ExtractIconEx,
//! PrivateExtractIcons, SHDefExtractIcon, ExtractAssociatedIcon and
//! SHGetImageList read and write them at their whole addresses, and
//! nothing in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::tests::{icon_colour, program_with_icons};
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

fn put(m: &mut High, at: u64, text: &str) -> u64 {
    let units: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    m.write_bytes_at(at, &units).unwrap();
    at
}

#[test]
fn the_extract_icon_family_takes_names_arrays_and_outs_above_4_gib_whole() {
    let root = crate::win32::crt::TestDir::drive("extract-icon-high").kept();
    std::fs::write(root.join("app.exe"), program_with_icons(true)).unwrap();
    let (ctx, mut m) = x64();
    let shell = |ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]| call(ctx, m, "SHELL32.dll", name, args);
    let path = put(&mut m, HEAP + 0x1_0000, "C:\\app.exe");
    let ansi = HEAP + 0x1_1000;
    m.write_bytes_at(ansi, b"C:\\app.exe\0").unwrap();
    // ExtractIcon(-1): how many groups; ExtractIconEx: a large and a small
    // handle into arrays above 4 GiB.
    assert_eq!(shell(&ctx, &mut m, "ExtractIconW", &[0, path, u64::from(u32::MAX)]), 2);
    assert_eq!(shell(&ctx, &mut m, "ExtractIconA", &[0, ansi, u64::from(u32::MAX)]), 2);
    let (large, small) = (HEAP + 0x2_0000, HEAP + 0x2_1000);
    assert_eq!(shell(&ctx, &mut m, "ExtractIconExW", &[path, 0, large, small, 2]), 2);
    let handle = |m: &mut High, at: u64| m.read_u64_at(at).unwrap() as u32;
    assert_eq!(icon_colour(&ctx, handle(&mut m, large), 32), (32, Some(2)));
    assert_eq!(icon_colour(&ctx, handle(&mut m, small), 16), (16, Some(1)));
    assert_eq!(icon_colour(&ctx, handle(&mut m, small + 8), 16), (16, Some(5)), "the second group's, 8 bytes on");
    // PrivateExtractIcons: the handle and the RT_ICON id.
    let (icons, ids) = (HEAP + 0x3_0000, HEAP + 0x3_1000);
    assert_eq!(call(&ctx, &mut m, "USER32.dll", "PrivateExtractIconsW", &[path, 0, 48, 48, icons, ids, 1, 0]), 1);
    assert_eq!(icon_colour(&ctx, handle(&mut m, icons), 48), (48, Some(4)));
    assert_eq!(m.read_u32_at(ids), Some(4));
    // SHDefExtractIcon: large in the low word, small in the high.
    let (big, little) = (HEAP + 0x4_0000, HEAP + 0x4_1000);
    assert_eq!(shell(&ctx, &mut m, "SHDefExtractIconW", &[path, 0, 0, big, little, 48 | 16 << 16]), 0);
    assert_eq!(icon_colour(&ctx, handle(&mut m, big), 48), (48, Some(4)));
    assert_eq!(icon_colour(&ctx, handle(&mut m, little), 16), (16, Some(1)));
    // ExtractAssociatedIcon: the file's own icon at the index there.
    let index = HEAP + 0x5_0000;
    m.write_u32_at(index, 1).unwrap();
    let own = shell(&ctx, &mut m, "ExtractAssociatedIconW", &[0, path, index]) as u32;
    assert_eq!(icon_colour(&ctx, own, 32), (32, Some(5)), "group 7, the second");
    // SHGetImageList: past SHIL_LAST, E_INVALIDARG and the out NULLed
    // where it is; an interface it has not, E_NOINTERFACE.
    let (riid, out) = (HEAP + 0x6_0000, HEAP + 0x6_1000);
    m.write_bytes_at(riid, &[0x11; 16]).unwrap();
    m.write_u64_at(out, 0xAAAA).unwrap();
    assert_eq!(shell(&ctx, &mut m, "SHGetImageList", &[99, riid, out]), 0x8007_0057);
    assert_eq!(m.read_u64_at(out), Some(0));
    m.write_u64_at(out, 0xAAAA).unwrap();
    assert_eq!(shell(&ctx, &mut m, "SHGetImageList", &[0, riid, out]), 0x8000_4002);
    assert_eq!(m.read_u64_at(out), Some(0));
    low_half_untouched(&m);
}
