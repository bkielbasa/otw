//! CRYPT32's OID function sets and SIPs in a 64-bit program whose
//! strings, structures and outs are above 4 GiB (#2028): read and written
//! at their whole addresses, an OID string whose low half is below 0x10000
//! taken as text (not as an OID number), the functions' addresses and
//! handles 8 bytes, and nothing written in the low 64 KiB.
//!
//! 64-bit layouts (wincrypt.h, mssip.h): CRYPT_OID_FUNC_ENTRY is
//! { LPCSTR pszOID; void *pvFuncAddr } at 0 and 8, 16 bytes; the
//! CryptEnumOIDFunction callback's value names and data are arrays of
//! pointers (8 bytes an entry), its types and sizes arrays of DWORDs.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::nt6::testing::High;

const HEAP: u64 = 0x8_0000_0000;

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, High::new())
}

fn call64(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u32 {
    let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
    crate::win32::x64::as_call(ctx, args, || super::call(ctx, m, name, &narrow)).unwrap_or_else(|| panic!("{name} not handled")).value
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn installed_functions_are_kept_and_given_back_whole() {
    let (ctx, mut m) = x64();
    // The set's name at the heap's start: its low half 0 was NULL.
    let name = HEAP;
    m.write_bytes_at(name, b"Otw2028Func\0").unwrap();
    let set = call64(&ctx, &mut m, "CryptInitOIDFunctionSet", &[name, 0]);
    assert_ne!(set, 0);
    // Two 16-byte entries: an OID string and an OID number, each with a
    // function above 4 GiB.
    let (oid, entries) = (HEAP + 0x2_0000, HEAP + 0x1_0000);
    m.write_bytes_at(oid, b"1.2.3.2028\0").unwrap();
    for (i, value) in [oid, 0x7_0000_5000, 2028, 0x7_0000_6000].into_iter().enumerate() {
        m.write_u64_at(entries + 8 * i as u64, value).unwrap();
    }
    assert_eq!(call64(&ctx, &mut m, "CryptInstallOIDFunctionAddress", &[0, 1, name, 2, entries, 0]), 1);
    // The OID asked for by another copy whose low half is 0x100: text.
    let asked = HEAP + 0x100;
    m.write_bytes_at(asked, b"1.2.3.2028\0").unwrap();
    let (out, handle) = (HEAP + 0x3_0000, HEAP + 0x3_0008);
    let get = |m: &mut High, oid: u64| {
        m.write_u64_at(out, u64::MAX).unwrap();
        m.write_u64_at(handle, u64::MAX).unwrap();
        let ok = call64(&ctx, m, "CryptGetOIDFunctionAddress", &[u64::from(set), 1, oid, 0, out, handle]);
        (ok, m.read_u64_at(out).unwrap(), m.read_u64_at(handle).unwrap())
    };
    assert_eq!(get(&mut m, asked), (1, 0x7_0000_5000, u64::from(set)));
    assert_eq!(get(&mut m, 2028), (1, 0x7_0000_6000, u64::from(set)));
    // Not found: both outs NULL, all 8 bytes.
    assert_eq!(get(&mut m, 2029), (0, 0, 0));
    low_half_untouched(&m);
}

#[test]
fn the_default_dll_list_and_the_enumeration_reach_the_programs_memory_whole() {
    let (ctx, mut m) = x64();
    let name = HEAP;
    m.write_bytes_at(name, b"Otw2028Default\0").unwrap();
    let set = u64::from(call64(&ctx, &mut m, "CryptInitOIDFunctionSet", &[name, 0]));
    registry::set(&format!("{OID_KEY}\\EncodingType 1\\Otw2028Default\\DEFAULT"), "Dll", 7, b"net2028.dll\0\0");
    let (list, size) = (HEAP + 0x1_0000, HEAP + 0x2_0000);
    m.write_u32_at(size, 100).unwrap();
    assert_eq!(call64(&ctx, &mut m, "CryptGetDefaultOIDDllList", &[set, 1, list, size]), 1);
    assert_eq!(m.read_u32_at(size), Some(13));
    let units: Vec<u8> = "net2028.dll\0\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    assert_eq!(m.read_bytes_at(list, units.len()), Some(units));

    // The walk: the callback above 4 GiB, its argument whole, the value
    // names through 8-byte pointers.
    registry::set_string(&format!("{OID_KEY}\\EncodingType 0\\Otw2028Enum\\#7"), "Dll", b"x2028.dll");
    let function = HEAP + 0x3_0000;
    m.write_bytes_at(function, b"Otw2028Enum\0").unwrap();
    m.low.result = 1;
    let (callback, argument) = (0x7_0000_8000, 0x9_0000_1234);
    assert_eq!(call64(&ctx, &mut m, "CryptEnumOIDFunction", &[u64::from(u32::MAX), function, 0, 0, argument, callback]), 1);
    let calls = m.take_calls();
    assert_eq!(calls.len(), 1);
    let (called, args) = &calls[0];
    assert_eq!((*called, args[3], args[8]), (callback, 1, argument));
    let value_name = m.read_u64_at(args[5]).unwrap();
    let value_data = m.read_u64_at(args[6]).unwrap();
    assert_eq!(read_text_at(&mut m, value_name, true), "Dll");
    assert_eq!(read_text_at(&mut m, value_data, true), "x2028.dll");
    assert_eq!((m.read_u32_at(args[4]), m.read_u32_at(args[7])), (Some(1), Some(20)));
    low_half_untouched(&m);
}

#[test]
fn a_files_subject_is_read_by_its_whole_name_into_a_whole_guid() {
    let drive = crate::win32::crt::TestDir::drive("crypt2028-subject");
    std::fs::write(drive.join("sub2028.cab"), b"MSCF\0\0\0\0").unwrap();
    let (ctx, mut m) = x64();
    let file = HEAP;
    let units: Vec<u8> = "C:\\sub2028.cab\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    m.write_bytes_at(file, &units).unwrap();
    let subject = 0xA_0000_0000;
    m.write_bytes_at(subject, &[0xAA; 16]).unwrap();
    assert_eq!(call64(&ctx, &mut m, "CryptSIPRetrieveSubjectGuid", &[file, 0, subject]), 1);
    assert_eq!(m.read_bytes_at(subject, 16), Some(CAB_SUBJECT.to_vec()));
    // A GUID no SIP is registered for: TRUST_E_SUBJECT_FORM_UNKNOWN, and
    // SIP_DISPATCH_INFO untouched.
    let (guid, info) = (HEAP + 0x1_0000, HEAP + 0x2_0000);
    m.write_bytes_at(guid, &[0x28; 16]).unwrap();
    m.write_bytes_at(info, &[0xAA; 56]).unwrap();
    assert_eq!(call64(&ctx, &mut m, "CryptSIPLoad", &[guid, 0, info]), 0);
    assert_eq!(ctx.shared.borrow().last_error, SUBJECT_FORM_UNKNOWN);
    assert_eq!(m.read_bytes_at(info, 56), Some(vec![0xAA; 56]));
    low_half_untouched(&m);
}
