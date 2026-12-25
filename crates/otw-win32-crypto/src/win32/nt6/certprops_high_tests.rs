//! A 64-bit program's properties, key provider information, key contexts,
//! enhanced key usages and outs above 4 GiB (#2157): read and written at
//! their whole addresses, the pointers in them whole, the same as below
//! 4 GiB and nothing written in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::certstore::high_tests::{both, hex, store_with, Twin, SERVER};
use crate::win32::GuestMemoryAt;

/// A property's bytes (CertGetCertificateContextProperty, its size asked
/// first), the pointers in it shown where they point.
fn property(t: &mut Twin, context: u64, id: u64) -> (u64, Vec<u8>, u64) {
    let size = t.put(&[0; 4]);
    t.dead();
    if t.crypt32("CertGetCertificateContextProperty", &[context, id, 0, size]) == 0 {
        return (0, Vec::new(), 0);
    }
    let needed = t.u32_at(size);
    let data = t.room(needed as usize);
    let ok = t.crypt32("CertGetCertificateContextProperty", &[context, id, data, size]);
    let got = t.u32_at(size) as usize;
    (ok, t.bytes_at(data, got), data)
}

#[test]
fn properties_and_key_information_above_4_gib_are_whole() {
    let lines = both(|t| {
        let mut lines = Vec::new();
        let (_, context) = store_with(t, SERVER);
        let (ok, hash, _) = property(t, context, 3);
        lines.push(format!("sha1 {ok} {}", hex(&hash)));
        // A friendly name set from a blob above, read back.
        let name = t.wide("high name");
        let blob = t.pointers(&[20, name]);
        assert_eq!(t.crypt32("CertSetCertificateContextProperty", &[context, 11, 0, blob]), 1);
        let (ok, bytes, _) = property(t, context, 11);
        lines.push(format!("friendly {ok} {}", String::from_utf16_lossy(&bytes.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<u16>>())));
        // CRYPT_KEY_PROV_INFO above, its strings above: given back packed
        // in the program's buffer, its pointers into that buffer.
        let (container, provider) = (t.wide("high-2157"), t.wide("Microsoft Enhanced Cryptographic Provider v1.0"));
        let info = t.room(48);
        t.m().write_u64_at(info, container).unwrap();
        t.m().write_u64_at(info + 8, provider).unwrap();
        t.m().write_u32_at(info + 16, 1).unwrap();
        t.m().write_u32_at(info + 40, 1).unwrap();
        assert_eq!(t.crypt32("CertSetCertificateContextProperty", &[context, 2, 0, info]), 1);
        let (ok, bytes, data) = property(t, context, 2);
        let pointer = |i: usize| u64::from_le_bytes(bytes[8 * i..8 * i + 8].try_into().unwrap());
        let (container_at, provider_at) = (pointer(0), pointer(1));
        lines.push(format!("prov-info {ok} size={} container={} provider={}", bytes.len(), t.place(container_at), t.place(provider_at)));
        assert!(container_at > data && container_at < data + bytes.len() as u64, "{container_at:#x} in {data:#x}");
        lines.push(format!("prov-info {} / {}", t.text_at(container_at, true), t.text_at(provider_at, true)));
        // No key for it: CryptAcquireCertificatePrivateKey's outs whole.
        let (key, spec, free) = (t.put(&[0xEE; 8]), t.put(&[0xEE; 4]), t.put(&[0xEE; 4]));
        let ok = t.crypt32("CryptAcquireCertificatePrivateKey", &[context, 0, 0, key, spec, free]);
        lines.push(format!("acquire {ok} last={:#x} key={:#x} spec={} free={}", t.error(), t.ptr_at(key), t.u32_at(spec), t.u32_at(free)));
        // A key context above (CERT_KEY_CONTEXT: hCryptProv at 8): the
        // cached handle given back whole.
        let key_context = t.room(24);
        t.m().write_u32_at(key_context, 24).unwrap();
        t.m().write_u64_at(key_context + 8, 0x5157_0000).unwrap();
        t.m().write_u32_at(key_context + 16, 1).unwrap();
        assert_eq!(t.crypt32("CertSetCertificateContextProperty", &[context, 5, 0x1_0000, key_context]), 1);
        let ok = t.crypt32("CryptAcquireCertificatePrivateKey", &[context, 1, 0, key, spec, free]);
        lines.push(format!("acquire-cached {ok} key={:#x} spec={}", t.ptr_at(key), t.u32_at(spec)));
        // The properties it has, in order.
        let mut ids = Vec::new();
        let mut id = 0;
        loop {
            id = t.crypt32("CertEnumCertificateContextProperties", &[context, id]);
            if id == 0 {
                break;
            }
            ids.push(id);
        }
        lines.push(format!("ids {ids:?}"));
        // Serialized into the program's buffer above.
        let size = t.put(&[0; 4]);
        assert_eq!(t.crypt32("CertSerializeCertificateStoreElement", &[context, 0, 0, size]), 1);
        let needed = t.u32_at(size);
        let out = t.room(needed as usize);
        assert_eq!(t.crypt32("CertSerializeCertificateStoreElement", &[context, 0, out, size]), 1);
        let bytes = t.bytes_at(out, needed as usize);
        lines.push(format!("serialized {needed} {}", hex(&bytes[..12])));
        assert!(bytes.windows(SERVER.len()).any(|w| w == SERVER));
        lines
    });
    assert!(lines.iter().any(|l| l == "friendly 1 high name\0"), "{lines:?}");
    assert!(lines.iter().any(|l| l.starts_with("acquire-cached 1 key=0x51570000")), "{lines:?}");
}

#[test]
fn enhanced_key_usages_above_4_gib_are_whole() {
    let lines = both(|t| {
        let mut lines = Vec::new();
        let (_, context) = store_with(t, SERVER);
        let show = |t: &mut Twin, what: &str, lines: &mut Vec<String>| {
            let size = t.put(&[0; 4]);
            // CERT_FIND_PROP_ONLY_ENHKEY_USAGE_FLAG: the property set.
            let ok = t.crypt32("CertGetEnhancedKeyUsage", &[context, 4, 0, size]);
            let needed = t.u32_at(size);
            if ok == 0 {
                lines.push(format!("{what} none last={:#x}", t.error()));
                return;
            }
            let out = t.room(needed as usize);
            assert_eq!(t.crypt32("CertGetEnhancedKeyUsage", &[context, 4, out, size]), 1);
            let count = t.u32_at(out);
            let list = t.ptr_at(out + 8);
            let oids: Vec<String> = (0..u64::from(count)).map(|i| { let at = t.ptr_at(list + 8 * i); t.text_at(at, false) }).collect();
            lines.push(format!("{what} size={needed} list={} {oids:?}", t.place(list)));
        };
        // CERT_ENHKEY_USAGE above, its list and OIDs above.
        let (server, email) = (t.text("1.3.6.1.5.5.7.3.1"), t.text("1.3.6.1.5.5.7.3.4"));
        let list = t.pointers(&[server, email]);
        let usage = t.pointers(&[2, list]);
        assert_eq!(t.crypt32("CertSetEnhancedKeyUsage", &[context, usage]), 1);
        show(t, "set", &mut lines);
        let client = t.text("1.3.6.1.5.5.7.3.2");
        assert_eq!(t.crypt32("CertAddEnhancedKeyUsageIdentifier", &[context, client]), 1);
        show(t, "added", &mut lines);
        assert_eq!(t.crypt32("CertRemoveEnhancedKeyUsageIdentifier", &[context, email]), 1);
        show(t, "removed", &mut lines);
        // The usages the contexts (a list above) are all valid for.
        let contexts = t.pointers(&[context]);
        let (number, size) = (t.put(&[0; 4]), t.put(&[0; 4]));
        assert_eq!(t.crypt32("CertGetValidUsages", &[1, contexts, number, 0, size]), 1);
        let needed = t.u32_at(size);
        let out = t.room(needed as usize);
        assert_eq!(t.crypt32("CertGetValidUsages", &[1, contexts, number, out, size]), 1);
        let count = t.u32_at(number);
        let oids: Vec<String> = (0..u64::from(count)).map(|i| { let at = t.ptr_at(out + 8 * i); t.text_at(at, false) }).collect();
        let first = t.ptr_at(out);
        lines.push(format!("valid {count} size={needed} first={} {oids:?}", t.place(first)));
        assert_eq!(t.crypt32("CertSetEnhancedKeyUsage", &[context, 0]), 1);
        show(t, "cleared", &mut lines);
        lines
    });
    assert!(lines[0].ends_with("[\"1.3.6.1.5.5.7.3.1\", \"1.3.6.1.5.5.7.3.4\"]"), "the list above read whole: {lines:?}");
    assert!(lines[1].contains("\"1.3.6.1.5.5.7.3.2\""), "{lines:?}");
    assert!(lines[2].ends_with("[\"1.3.6.1.5.5.7.3.2\", \"1.3.6.1.5.5.7.3.1\"]"), "{lines:?}");
    assert!(lines[3].starts_with("valid 1 "), "{lines:?}");
}
