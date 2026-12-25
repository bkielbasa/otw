//! What a 64-bit program registers (#2157): the names, GUIDs and
//! structures above 4 GiB taken whole, SIP_ADD_NEWPROVIDER,
//! CRYPT_REGISTER_ACTIONID and CRYPT_PROVIDER_REGDEFUSAGE read in their
//! 64-bit layouts (8-byte pointers, the leading DWORD padded to 8) where
//! they were read as 32-bit ones, and the policy flags' out written whole.
//! The same registry as below 4 GiB, nothing written in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{OID_KEY, PROVIDERS, TRUST_KEY};
use crate::win32::nt6::certstore::high_tests::{both, Twin};
use crate::win32::registry;

/// {B2157000-1111-2222-3333-444455556666}, as its bytes.
const GUID: [u8; 16] = [0x00, 0x70, 0x15, 0xB2, 0x11, 0x11, 0x22, 0x22, 0x33, 0x33, 0x44, 0x44, 0x55, 0x55, 0x66, 0x66];
const GUID_TEXT: &str = "{B2157000-1111-2222-3333-444455556666}";

fn value(key: &str, name: &str) -> String {
    registry::query(key, name).map_or("-".into(), |(_, data)| String::from_utf8_lossy(&data).into_owned())
}

fn wintrust(t: &mut Twin, name: &str, args: &[u64]) -> u64 {
    t.call("WINTRUST.dll", name, args)
}

#[test]
fn registrations_of_a_64_bit_program_read_its_structures_whole() {
    let lines = both(|t| {
        let mut lines = Vec::new();
        // An OID function: every string above.
        let (function, oid, dll, entry) = (t.text("CryptDllEncodeObject2157"), t.text("1.3.6.1.4.1.2157.1"), t.wide("high2157.dll"), t.text("Encode2157"));
        assert_eq!(t.crypt32("CryptRegisterOIDFunction", &[1, function, oid, dll, entry]), 1);
        let key = format!("{OID_KEY}\\EncodingType 1\\CryptDllEncodeObject2157\\1.3.6.1.4.1.2157.1");
        lines.push(format!("oid {} {}", value(&key, "Dll"), value(&key, "FuncName")));
        assert_eq!(t.crypt32("CryptUnregisterOIDFunction", &[1, function, oid]), 1);
        lines.push(format!("oid gone={}", !registry::key_exists(&key)));
        // A default DLL list, its DLLs' names above.
        let (revocation, first) = (t.text("CertDllVerifyRevocation2157"), t.wide("first2157.dll"));
        assert_eq!(t.crypt32("CryptRegisterDefaultOIDFunction", &[0, revocation, 0, first]), 1);
        let default = format!("{OID_KEY}\\EncodingType 0\\CertDllVerifyRevocation2157\\DEFAULT");
        lines.push(format!("default {:?}", super::dll_list(&default)));
        assert_eq!(t.crypt32("CryptUnregisterDefaultOIDFunction", &[0, revocation, first]), 1);
        registry::delete_key(&default);
        // SIP_ADD_NEWPROVIDER: cbStruct, then ten pointers of 8 bytes.
        let guid = t.put(&GUID);
        let sip_dll = t.wide("SIP2157.DLL");
        let names: Vec<u64> = ["Is2157", "Get2157", "Put2157", "Create2157", "Verify2157", "Remove2157"].iter().map(|n| t.wide(n)).collect();
        let sip = t.pointers(&[88, guid, sip_dll, 0, names[0], names[1], names[2], names[3], names[4], names[5], 0]);
        assert_eq!(t.crypt32("CryptSIPAddProvider", &[sip]), 1);
        let get = format!("{OID_KEY}\\EncodingType 0\\CryptSIPDllGetSignedDataMsg\\{GUID_TEXT}");
        let is = format!("{OID_KEY}\\EncodingType 0\\CryptSIPDllIsMyFileType\\{GUID_TEXT}");
        lines.push(format!("sip {} {} / {}", value(&get, "Dll"), value(&get, "FuncName"), value(&is, "FuncName")));
        assert_eq!(t.crypt32("CryptSIPRemoveProvider", &[guid]), 1);
        lines.push(format!("sip gone={}", !registry::key_exists(&get)));
        // A 32-bit one's size is too small for a 64-bit program's.
        t.m().write_bytes_at(sip, &44u32.to_le_bytes()).unwrap();
        t.dead();
        lines.push(format!("sip-small {} last={}", t.crypt32("CryptSIPAddProvider", &[sip]), t.error()));
        // CRYPT_REGISTER_ACTIONID: cbStruct (8 in all), eight entries of
        // {cbStruct, DLL, function}, 24 bytes each.
        let trust_dll = t.wide("trust2157.dll");
        let mut action = vec![200];
        for (i, provider) in PROVIDERS.iter().enumerate() {
            let function = if i == 1 { 0 } else { t.wide(&format!("{provider}2157")) };
            action.extend([24, trust_dll, function]);
        }
        let action = t.pointers(&action);
        assert_eq!(wintrust(t, "WintrustAddActionID", &[guid, 0, action]), 1);
        for provider in ["Initialization", "Message", "Cleanup"] {
            let key = format!("{TRUST_KEY}\\{provider}\\{GUID_TEXT}");
            lines.push(format!("action {provider} {} {}", value(&key, "$DLL"), value(&key, "$Function")));
        }
        assert_eq!(wintrust(t, "WintrustRemoveActionID", &[guid]), 1);
        // CRYPT_PROVIDER_REGDEFUSAGE: cbStruct, then four pointers.
        let (usage, alloc, free) = (t.text("1.3.6.1.4.1.2157.2"), t.text("Alloc2157"), t.text("Free2157"));
        let default_usage = t.pointers(&[40, guid, trust_dll, alloc, free]);
        assert_eq!(wintrust(t, "WintrustAddDefaultForUsage", &[usage, default_usage]), 1);
        let key = format!("{TRUST_KEY}\\Usages\\1.3.6.1.4.1.2157.2");
        lines.push(format!("usage {} {} {} {}", value(&key, "$DLL"), value(&key, "CallbackAllocFunction"), value(&key, "CallbackFreeFunction"), value(&key, "DefaultId")));
        registry::delete_key(&key);
        // The policy flags into an out above.
        let flags = t.put(&[0xEE; 4]);
        wintrust(t, "WintrustGetRegPolicyFlags", &[flags]);
        lines.push(format!("policy {:#x}", t.u32_at(flags)));
        lines
    });
    assert_eq!(lines[0], "oid high2157.dll Encode2157");
    assert_eq!(lines[3], "sip SIP2157.DLL Get2157 / Is2157");
    assert_eq!(lines[5], "sip-small 0 last=87");
    assert_eq!(lines[7], "action Message - -", "an entry without its function is left out");
    assert!(lines[9].starts_with("usage trust2157.dll Alloc2157 Free2157 {B2157000-"), "{lines:?}");
}
