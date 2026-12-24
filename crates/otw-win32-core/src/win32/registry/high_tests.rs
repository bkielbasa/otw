//! A 64-bit program's names, buffers and outs above 4 GiB reach the
//! `Reg*` calls whole (#1962): the 64-bit MSYS2 runtime and Chromium keep
//! them in heaps at 0x8_0000_0000 and on stacks at 0x6_0000_0000, whose
//! low halves are 0. Nothing is written at the low halves.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::testing::{drive, user, HKCU};
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, unicode, ApiContext, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;
const STACK: u64 = 0x6_0000_0000;
const REG_SZ: u64 = 1;

fn call(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, "ADVAPI32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn put(m: &mut High, at: u64, text: &str) -> u64 {
    let units: Vec<u16> = text.encode_utf16().collect();
    unicode::write_wide_at(m, at, &units, true);
    at
}

fn text_at(m: &mut High, at: u64) -> String {
    String::from_utf16_lossy(&unicode::read_wstr_at(m, at))
}

#[test]
fn keys_are_made_set_read_listed_and_described_through_buffers_above_4_gib() {
    let _root = drive("high1962");
    let token = user(1000, false);
    super::set_current_user(&token.hkcu());
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = true;
        shared.token = token;
    }
    let mut m = High::new();
    let path = put(&mut m, HEAP + 0x100, "Software\\Otw1962High");
    let value = put(&mut m, HEAP + 0x180, "Colour");
    let data = put(&mut m, HEAP + 0x1C0, "blue");
    // RegCreateKeyExW(root, name, 0, class, options, access, attributes, &key, &disposition).
    let (out, disposition) = (STACK + 0x10, STACK + 0x18);
    assert_eq!(call(&ctx, &mut m, "RegCreateKeyExW", &[u64::from(HKCU), path, 0, 0, 0, 0xF_003F, 0, out, disposition]), 0);
    let key = m.read_u64_at(out).unwrap();
    assert_ne!(key, 0);
    assert_eq!(m.read_u32_at(disposition), Some(1), "REG_CREATED_NEW_KEY");
    // RegSetValueExW(key, name, 0, type, data, size).
    assert_eq!(call(&ctx, &mut m, "RegSetValueExW", &[key, value, 0, REG_SZ, data, 10]), 0);
    // RegQueryValueExW(key, name, 0, &type, data, &size).
    let (kind, buffer, size) = (STACK + 0x20, HEAP + 0x400, STACK + 0x28);
    let _ = m.write_u32_at(size, 0x80);
    assert_eq!(call(&ctx, &mut m, "RegQueryValueExW", &[key, value, 0, kind, buffer, size]), 0);
    assert_eq!((m.read_u32_at(kind), m.read_u32_at(size), text_at(&mut m, buffer)), (Some(1), Some(10), "blue".to_string()));
    // RegOpenKeyExW(root, name, 0, KEY_READ, &key).
    let opened = STACK + 0x30;
    assert_eq!(call(&ctx, &mut m, "RegOpenKeyExW", &[u64::from(HKCU), path, 0, 0x2_0019, opened]), 0);
    let reader = m.read_u64_at(opened).unwrap();
    assert_ne!(reader, 0);
    // RegEnumValueW(key, index, name, &name_len, 0, &type, data, &size).
    let (name, name_len, kind, buffer, size) = (HEAP + 0x500, STACK + 0x40, STACK + 0x44, HEAP + 0x600, STACK + 0x48);
    let _ = m.write_u32_at(name_len, 32);
    let _ = m.write_u32_at(size, 0x80);
    assert_eq!(call(&ctx, &mut m, "RegEnumValueW", &[reader, 0, name, name_len, 0, kind, buffer, size]), 0);
    assert_eq!((text_at(&mut m, name), m.read_u32_at(name_len), m.read_u32_at(kind)), ("Colour".to_string(), Some(6), Some(1)));
    assert_eq!((text_at(&mut m, buffer), m.read_u32_at(size)), ("blue".to_string(), Some(10)));
    // A subkey, listed with RegEnumKeyExW(key, index, name, &len, 0, class, &class_len, &written).
    let sub = put(&mut m, HEAP + 0x700, "Sub");
    assert_eq!(call(&ctx, &mut m, "RegCreateKeyExW", &[key, sub, 0, 0, 0, 0xF_003F, 0, STACK + 0x50, 0]), 0);
    let (name, name_len, class, class_len, written) = (HEAP + 0x800, STACK + 0x58, HEAP + 0x880, STACK + 0x5C, STACK + 0x60);
    let _ = m.write_u32_at(name_len, 32);
    let _ = m.write_u32_at(class_len, 8);
    let _ = m.write_u64_at(written, u64::MAX);
    assert_eq!(call(&ctx, &mut m, "RegEnumKeyExW", &[reader, 0, name, name_len, 0, class, class_len, written]), 0);
    assert_eq!((text_at(&mut m, name), m.read_u32_at(name_len), m.read_u32_at(class_len)), ("Sub".to_string(), Some(3), Some(0)));
    assert_eq!(m.read_u64_at(written), Some(0));
    // RegQueryInfoKeyW(key, class, &class_len, 0, &subkeys, &max_subkey, &max_class,
    // &values, &max_value_name, &max_value, &security, &written).
    let info = STACK + 0x100;
    let _ = m.write_u32_at(info + 4, 8);
    let mut args = vec![reader, HEAP + 0x900, info + 4, 0];
    args.extend((0..7).map(|i| info + 8 + 4 * i));
    args.push(info + 0x40);
    assert_eq!(call(&ctx, &mut m, "RegQueryInfoKeyW", &args), 0);
    assert_eq!((m.read_u32_at(info + 8), m.read_u32_at(info + 8 + 4 * 3)), (Some(1), Some(1)), "a subkey and a value");
    assert_ne!(m.read_u64_at(info + 0x40), Some(0), "the last write's time");
    // RegGetValueW(root, subkey, value, RRF_RT_ANY, &type, data, &size).
    let (kind, buffer, size) = (STACK + 0x70, HEAP + 0xA00, STACK + 0x78);
    let _ = m.write_u32_at(size, 0x80);
    assert_eq!(call(&ctx, &mut m, "RegGetValueW", &[u64::from(HKCU), path, value, 0xFFFF, kind, buffer, size]), 0);
    assert_eq!((m.read_u32_at(kind), m.read_u32_at(size), text_at(&mut m, buffer)), (Some(1), Some(10), "blue".to_string()));
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// RegSetKeySecurity takes a 64-bit program's descriptor above 4 GiB
/// whole, and its DACL at the address the descriptor holds (an absolute
/// one's pointer above 4 GiB, #2028); RegGetKeySecurity gives the key's
/// back into a buffer above 4 GiB.
#[test]
fn a_keys_descriptor_and_its_dacl_above_4_gib_are_set_and_read_whole() {
    use crate::win32::security::{acl, descriptor, sid::{self, Sid}};
    use crate::win32::GuestMemory;
    let _root = drive("high2028");
    let token = user(1000, false);
    super::set_current_user(&token.hkcu());
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = true;
        shared.token = token;
    }
    let mut m = High::new();
    let path = put(&mut m, HEAP + 0x100, "Software\\Otw2028High");
    assert_eq!(call(&ctx, &mut m, "RegCreateKeyExW", &[u64::from(HKCU), path, 0, 0, 0, 0xF_003F, 0, STACK + 0x10, 0]), 0);
    let key = m.read_u64_at(STACK + 0x10).unwrap();
    // An absolute SECURITY_DESCRIPTOR (SE_DACL_PRESENT) whose DACL
    // pointer is above 4 GiB.
    let dacl = acl::build(&[acl::Ace::new(0, 0, 0x1000_0000, Sid::parse(sid::USERS).unwrap())]);
    let _ = m.write_bytes_at(HEAP + 0x2000, &dacl);
    let mut absolute = vec![1, 0, 0x04, 0x00];
    // (Padding, then the owner, group and SACL pointers.)
    absolute.extend_from_slice(&[0; 28]);
    absolute.extend_from_slice(&(HEAP + 0x2000).to_le_bytes());
    let _ = m.write_bytes_at(HEAP + 0x1000, &absolute);
    assert_eq!(call(&ctx, &mut m, "RegSetKeySecurity", &[key, 4, HEAP + 0x1000]), 0);
    // RegGetKeySecurity(key, DACL_SECURITY_INFORMATION, buffer, &length).
    let _ = m.write_u32_at(STACK + 0x20, 0x200);
    assert_eq!(call(&ctx, &mut m, "RegGetKeySecurity", &[key, 4, HEAP + 0x3000, STACK + 0x20]), 0);
    let length = m.read_u32_at(STACK + 0x20).unwrap() as usize;
    let text = descriptor::to_sddl(&m.read_bytes_at(HEAP + 0x3000, length).unwrap(), 4).unwrap();
    // (GENERIC_ALL is kept as the key's own rights, KEY_ALL_ACCESS.)
    assert!(text.contains("(A;;KA;;;BU)"), "{text}");
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}
