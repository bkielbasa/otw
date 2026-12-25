//! SHLWAPI's registry wrappers hand a 64-bit program's pointers on whole
//! (#2028): SHEnumKeyEx, SHEnumValue and SHQueryInfoKey called the Reg
//! functions with the names, buffers and outs cut to their low halves.
//! Every pointer is at 0x8_0000_0000 or above (the first at its start, its
//! low half 0); nothing lands in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, unicode, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;
const HKCU: u64 = 0x8000_0001;

fn call(ctx: &ApiContext, m: &mut High, dll: &str, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, dll, &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn put(m: &mut High, at: u64, text: &str, wide: bool) -> u64 {
    if wide {
        unicode::write_wide_at(m, at, &text.encode_utf16().collect::<Vec<_>>(), true);
    } else {
        m.write_bytes_at(at, &[text.as_bytes(), b"\0"].concat()).unwrap();
    }
    at
}

fn text(m: &mut High, at: u64, wide: bool) -> String {
    if wide {
        String::from_utf16_lossy(&unicode::read_wstr_at(m, at))
    } else {
        String::from_utf8_lossy(&crate::win32::read_cstr_at(m, at)).into_owned()
    }
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn registry_wrappers_take_names_buffers_and_outs_whole() {
    for wide in [true, false] {
        let s = if wide { "W" } else { "A" };
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        let mut m = High::new();
        let slot = HEAP + 0x10;
        let path = put(&mut m, HEAP + 0x100, &format!("Software\\OTW2028Shl{s}"), wide);
        assert_eq!(call(&ctx, &mut m, "ADVAPI32.dll", &format!("RegCreateKeyEx{s}"), &[HKCU, path, 0, 0, 0, 0xF003F, 0, slot, 0]), 0);
        let key = m.read_u64_at(slot).unwrap();
        let sub = put(&mut m, HEAP + 0x200, "sub", wide);
        assert_eq!(call(&ctx, &mut m, "ADVAPI32.dll", &format!("RegCreateKeyEx{s}"), &[key, sub, 0, 0, 0, 0xF003F, 0, slot + 8, 0]), 0);
        let value = put(&mut m, HEAP + 0x300, "val", wide);
        let data = HEAP + 0x380;
        m.write_u32_at(data, 7).unwrap();
        assert_eq!(call(&ctx, &mut m, "ADVAPI32.dll", &format!("RegSetValueEx{s}"), &[key, value, 0, 4, data, 4]), 0);
        // SHEnumKeyEx(key, index, name, &size): the name at the heap's start.
        let (name, size) = (HEAP, HEAP + 0x400);
        m.write_u32_at(size, 32).unwrap();
        assert_eq!(call(&ctx, &mut m, "SHLWAPI.dll", &format!("SHEnumKeyEx{s}"), &[key, 0, name, size]), 0, "{s}");
        assert_eq!((text(&mut m, name, wide), m.read_u32_at(size)), ("sub".to_string(), Some(3)), "{s}");
        // SHEnumValue(key, index, name, &size, &type, data, &data size).
        let (kind, back, back_size) = (HEAP + 0x500, HEAP + 0x600, HEAP + 0x700);
        m.write_u32_at(size, 32).unwrap();
        m.write_u32_at(back_size, 4).unwrap();
        assert_eq!(call(&ctx, &mut m, "SHLWAPI.dll", &format!("SHEnumValue{s}"), &[key, 0, name, size, kind, back, back_size]), 0, "{s}");
        assert_eq!(text(&mut m, name, wide), "val");
        assert_eq!((m.read_u32_at(kind), m.read_u32_at(back), m.read_u32_at(back_size)), (Some(4), Some(7), Some(4)), "{s}");
        // SHQueryInfoKey(key, &subkeys, &longest subkey, &values, &longest value name).
        let counts = HEAP + 0x800;
        assert_eq!(call(&ctx, &mut m, "SHLWAPI.dll", &format!("SHQueryInfoKey{s}"), &[key, counts, counts + 4, counts + 8, counts + 12]), 0, "{s}");
        assert_eq!((m.read_u32_at(counts), m.read_u32_at(counts + 8)), (Some(1), Some(1)), "{s}: a subkey, a value");
        assert_ne!(m.read_u32_at(counts + 4), Some(0), "{s}: the longest subkey name");
        call(&ctx, &mut m, "ADVAPI32.dll", "RegCloseKey", &[key]);
        low_half_untouched(&m);
    }
}
