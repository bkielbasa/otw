//! ADVAPI32's and USERENV's small functions of a 64-bit program whose
//! SIDs, names, buffers and outs are above 4 GiB (Round 18 of #2028):
//! InitializeSid, EqualPrefixSid and RegDeleteKeyValue read and wrote at
//! the low halves, the USERENV folders, GetProfileType and
//! CreateEnvironmentBlock wrote there. The same calls below 4 GiB and
//! above it give the same answers, and the run above writes nothing in the
//! low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, unicode, ApiContext, GuestMemory, GuestMemoryAt};

const LOW: u64 = 0x0010_0000;
const HEAP: u64 = 0x8_0000_0000;
/// HKEY_CURRENT_USER as a 64-bit program has it, sign-extended.
const HKCU: u64 = 0xFFFF_FFFF_8000_0001;

fn call(ctx: &ApiContext, m: &mut High, dll: &str, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, dll, &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn put(m: &mut High, at: u64, text: &str, wide: bool) -> u64 {
    if wide {
        unicode::write_wide_at(m, at, &text.encode_utf16().collect::<Vec<_>>(), true);
    } else {
        m.write_bytes_at(at, &[text.as_bytes(), &[0]].concat()).unwrap();
    }
    at
}

fn run(base: u64) -> (Vec<String>, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let mut lines = Vec::new();
    // SIDs: S-1-5-21-1-2-1001 started over bytes 0x77, and compared.
    let (sid, other, authority) = (base + 0x100, base + 0x140, base + 0x180);
    m.write_bytes_at(authority, &[0, 0, 0, 0, 0, 5]).unwrap();
    m.write_bytes_at(sid, &[0x77; 24]).unwrap();
    lines.push(format!("InitializeSid {}", call(&ctx, &mut m, "ADVAPI32.dll", "InitializeSid", &[sid, authority, 4])));
    for (i, sub) in [21u32, 1, 2, 1001].into_iter().enumerate() {
        m.write_u32_at(sid + 8 + 4 * i as u64, sub).unwrap();
    }
    lines.push(format!("  {:02x?}", m.read_bytes_at(sid, 24).unwrap()));
    let copy = m.read_bytes_at(sid, 24).unwrap();
    m.write_bytes_at(other, &copy).unwrap();
    m.write_u32_at(other + 20, 500).unwrap();
    lines.push(format!("EqualPrefixSid {}", call(&ctx, &mut m, "ADVAPI32.dll", "EqualPrefixSid", &[sid, other])));
    m.write_u32_at(other + 16, 3).unwrap();
    lines.push(format!("EqualPrefixSid other {}", call(&ctx, &mut m, "ADVAPI32.dll", "EqualPrefixSid", &[sid, other])));
    // RegDeleteKeyValue of a subkey's value, and of the key's own.
    for wide in [true, false] {
        let s = if wide { "W" } else { "A" };
        let (key_name, value, slot, data) = (base + 0x200, base + 0x300, base + 0x380, base + 0x390);
        put(&mut m, key_name, &format!("Software\\OTW2028R18-{base:x}"), wide);
        put(&mut m, value, "v", wide);
        let created = call(&ctx, &mut m, "ADVAPI32.dll", &format!("RegCreateKeyEx{s}"), &[HKCU, key_name, 0, 0, 0, 0xF003F, 0, slot, 0]);
        let key = m.read_u64_at(slot).unwrap();
        m.write_u32_at(data, 7).unwrap();
        let set = call(&ctx, &mut m, "ADVAPI32.dll", &format!("RegSetValueEx{s}"), &[key, value, 0, 4, data, 4]);
        let deleted = call(&ctx, &mut m, "ADVAPI32.dll", &format!("RegDeleteKeyValue{s}"), &[HKCU, key_name, value]);
        let again = call(&ctx, &mut m, "ADVAPI32.dll", &format!("RegDeleteKeyValue{s}"), &[HKCU, key_name, value]);
        call(&ctx, &mut m, "ADVAPI32.dll", &format!("RegSetValueEx{s}"), &[key, value, 0, 4, data, 4]);
        let own = call(&ctx, &mut m, "ADVAPI32.dll", &format!("RegDeleteKeyValue{s}"), &[key, 0, value]);
        let gone = call(&ctx, &mut m, "ADVAPI32.dll", &format!("RegQueryValueEx{s}"), &[key, value, 0, 0, 0, 0]);
        lines.push(format!("RegDeleteKeyValue{s}: created {created} set {set} deleted {deleted} again {again} own {own} gone {gone}"));
        call(&ctx, &mut m, "ADVAPI32.dll", "RegCloseKey", &[key]);
    }
    // USERENV's folders, profile type and environment block.
    for name in ["GetProfilesDirectoryW", "GetAllUsersProfileDirectoryA", "GetDefaultUserProfileDirectoryW"] {
        let (buffer, size) = (base + 0x400, base + 0x600);
        m.write_u32_at(size, 260).unwrap();
        let answer = call(&ctx, &mut m, "USERENV.dll", name, &[buffer, size]);
        let text = if name.ends_with('W') { String::from_utf16_lossy(&unicode::read_wstr_at(&mut m, buffer)) } else { String::from_utf8_lossy(&crate::win32::read_cstr_at(&mut m, buffer)).into_owned() };
        lines.push(format!("{name}: {answer} {:?} {text}", m.read_u32_at(size)));
    }
    let kind = base + 0x700;
    m.write_u32_at(kind, 0xEEEE).unwrap();
    lines.push(format!("GetProfileType {} {:?}", call(&ctx, &mut m, "USERENV.dll", "GetProfileType", &[kind]), m.read_u32_at(kind)));
    let out = base + 0x710;
    lines.push(format!("CreateEnvironmentBlock {}", call(&ctx, &mut m, "USERENV.dll", "CreateEnvironmentBlock", &[out, 0, 1])));
    let block = m.read_u64_at(out).unwrap();
    lines.push(format!("  block {}", block != 0));
    lines.push(format!("DestroyEnvironmentBlock {}", call(&ctx, &mut m, "USERENV.dll", "DestroyEnvironmentBlock", &[block])));
    (lines, m)
}

#[test]
fn advapi32s_and_userenvs_small_functions_take_a_64_bit_programs_addresses_whole() {
    let (low, _) = run(LOW);
    let (high, m) = run(HEAP);
    assert_eq!(high, low);
    assert_eq!(low[0], "InitializeSid 1");
    assert_eq!(low[2..4], ["EqualPrefixSid 1".to_string(), "EqualPrefixSid other 0".to_string()]);
    assert!(low.iter().any(|l| l == "RegDeleteKeyValueW: created 0 set 0 deleted 0 again 2 own 0 gone 2"), "{low:#?}");
    assert!(low.iter().any(|l| l == "GetProfileType 1 Some(0)"), "{low:#?}");
    assert!(low.iter().any(|l| l == "  block true"), "{low:#?}");
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}
