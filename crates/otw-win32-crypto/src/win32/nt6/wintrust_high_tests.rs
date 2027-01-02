//! A 64-bit program's WINTRUST_DATA, its file and blob information, the
//! action GUID, the objects CryptQueryObject and CryptMsgUpdate take, the
//! names and outs above 4 GiB (#2157): WinVerifyTrust read the pointers in
//! WINTRUST_DATA as their low halves. The same answers as below 4 GiB,
//! nothing written in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::certstore::high_tests::{both, context_fields, hex, store_with, Twin, SERVER};
use super::{layout, ACTIONS, BLOB_INFO, FILE_INFO, PROVIDER_CERT, WINTRUST_DATA, WTD_CHOICE_BLOB, WTD_CHOICE_FILE, WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY};
use crate::win32::crt::TestDir;
use crate::win32::GuestMemoryAt;

const SIGNED64: &[u8] = include_bytes!("../trust/testdata/signed64.exe");

fn wintrust(t: &mut Twin, name: &str, args: &[u64]) -> u64 {
    t.call("WINTRUST.dll", name, args)
}

/// WinVerifyTrust of `file` in memory (WTD_CHOICE_BLOB), everything above:
/// its result and the WINTRUST_DATA.
fn verify(t: &mut Twin, file: &[u8], action: u32) -> (u64, u64) {
    let guid = t.put(&ACTIONS[0]);
    let bytes = t.put(file);
    let (b, size) = layout(BLOB_INFO, true);
    let info = t.room(size);
    t.m().write_u32_at(info, size as u32).unwrap();
    t.m().write_u32_at(info + b[3] as u64, file.len() as u32).unwrap();
    t.m().write_u64_at(info + b[4] as u64, bytes).unwrap();
    let (d, size) = layout(WINTRUST_DATA, true);
    let data = t.room(size);
    t.m().write_u32_at(data, size as u32).unwrap();
    t.m().write_u32_at(data + d[3] as u64, 2).unwrap();
    t.m().write_u32_at(data + d[5] as u64, WTD_CHOICE_BLOB).unwrap();
    t.m().write_u64_at(data + d[6] as u64, info).unwrap();
    t.m().write_u32_at(data + d[7] as u64, action).unwrap();
    t.m().write_u64_at(data + d[8] as u64, 0xEEEE_EEEE_EEEE).unwrap();
    (wintrust(t, "WinVerifyTrust", &[u64::MAX, guid, data]), data)
}

fn wide_name(t: &mut Twin, function: &str, args: &[u64], out: u64) -> String {
    let n = t.crypt32(function, args);
    format!("{n} {}", t.text_at(out, function.ends_with('W')))
}

#[test]
fn verifying_a_signature_described_above_4_gib_reads_it_whole() {
    crate::win32::trust::trust_test_root();
    let lines = both(|t| {
        let mut lines = Vec::new();
        let (result, data) = verify(t, SIGNED64, WTD_STATEACTION_VERIFY);
        let d = layout(WINTRUST_DATA, true).0;
        let state = t.ptr_at(data + d[8] as u64);
        lines.push(format!("verify {result:#x} state={}", t.place(state)));
        let provider = wintrust(t, "WTHelperProvDataFromStateData", &[state]);
        let signer = wintrust(t, "WTHelperGetProvSignerFromChain", &[provider, 0, 0, 0]);
        let cert = wintrust(t, "WTHelperGetProvCertFromChain", &[signer, 0]);
        let context = { let at = cert + layout(PROVIDER_CERT, true).0[1] as u64; t.ptr_at(at) };
        lines.push(format!("provider {} signer {} cert {} context {}", t.place(provider), t.place(signer), t.place(cert), t.place(context)));
        // The signer's names into buffers above.
        let out = t.room(256);
        lines.push(wide_name(t, "CertGetNameStringW", &[context, 4, 0, 0, out, 64], out));
        lines.push(wide_name(t, "CertGetNameStringA", &[context, 4, 1, 0, out, 64], out));
        let (_, _, info, _) = context_fields(t, context);
        let (size, at) = (t.u32_at(info + 80), t.ptr_at(info + 88));
        let subject = t.bytes_at(at, size as usize);
        let name = t.blob(Some(&subject));
        lines.push(wide_name(t, "CertNameToStrW", &[1, name, 3, out, 128], out));
        lines.push(wide_name(t, "CertNameToStrA", &[1, name, 3, out, 128], out));
        // Closed through the state read whole.
        t.m().write_u32_at(data + d[7] as u64, WTD_STATEACTION_CLOSE).unwrap();
        let guid = t.put(&ACTIONS[0]);
        let closed = wintrust(t, "WinVerifyTrust", &[0, guid, data]);
        let gone = wintrust(t, "WTHelperProvDataFromStateData", &[state]);
        lines.push(format!("closed {closed:#x} gone={}", (gone == 0) as u32));
        // A tampered file: the digest's error.
        let mut tampered = SIGNED64.to_vec();
        tampered[0x400] ^= 1;
        let (result, _) = verify(t, &tampered, 0);
        lines.push(format!("tampered {result:#x}"));
        lines
    });
    crate::win32::trust::TEST_ROOTS.with(|r| r.borrow_mut().clear());
    assert_eq!(lines[0], "verify 0x0 state=otw");
    assert!(lines.iter().any(|l| l == "16 OTW Test Signer"), "{lines:?}");
}

#[test]
fn objects_and_messages_above_4_gib_are_read_whole() {
    let lines = both(|t| {
        let mut lines = Vec::new();
        // CryptQueryObject of a file in memory above, its outs above.
        let object = t.blob(Some(SIGNED64));
        let outs = t.room(48);
        let args = [2, object, 1 << 10, 2, 0, outs, outs + 8, outs + 16, outs + 24, outs + 32, outs + 40];
        let ok = t.crypt32("CryptQueryObject", &args);
        let (store, message) = (t.ptr_at(outs + 24), t.ptr_at(outs + 32));
        lines.push(format!("query {ok} encoding={:#x} content={} format={} store={} message={}", t.u32_at(outs), t.u32_at(outs + 8), t.u32_at(outs + 16), t.place(store), t.place(message)));
        // The signer's count and information into buffers above.
        let (size, count) = (t.put(&4u32.to_le_bytes()), t.room(4));
        let ok = t.crypt32("CryptMsgGetParam", &[message, 5, 0, count, size]);
        lines.push(format!("signers {ok} {}", t.u32_at(count)));
        t.m().write_u32_at(size, 0).unwrap();
        assert_eq!(t.crypt32("CryptMsgGetParam", &[message, 6, 0, 0, size]), 1);
        let needed = t.u32_at(size);
        let signer = t.room(needed as usize);
        assert_eq!(t.crypt32("CryptMsgGetParam", &[message, 6, 0, signer, size]), 1);
        // CMSG_SIGNER_INFO: Issuer at 8, SerialNumber at 24, their bytes
        // in the buffer.
        let (issuer_size, issuer_at) = (t.u32_at(signer + 8), t.ptr_at(signer + 16));
        let (serial_size, serial_at) = (t.u32_at(signer + 24), t.ptr_at(signer + 32));
        lines.push(format!("signer-info {needed} issuer={issuer_size}@{} serial={serial_size}@{}", t.place(issuer_at), t.place(serial_at)));
        // The signer's certificate by them (a CERT_INFO above).
        let info = t.room(96);
        t.m().write_u32_at(info + 8, serial_size).unwrap();
        t.m().write_u64_at(info + 16, serial_at).unwrap();
        t.m().write_u32_at(info + 48, issuer_size).unwrap();
        t.m().write_u64_at(info + 56, issuer_at).unwrap();
        let found = t.crypt32("CertFindCertificateInStore", &[store, 1, 0, 0xB_0000, info, 0]);
        let out = t.room(128);
        let name = if found == 0 { String::new() } else { wide_name(t, "CertGetNameStringW", &[found, 4, 0, 0, out, 64], out) };
        lines.push(format!("found {} {name}", t.place(found)));
        assert_eq!(t.crypt32("CryptMsgClose", &[message]), 1);
        // A PKCS #7 of the program's (a store saved so) decoded from bytes
        // above.
        let (saved_store, _) = store_with(t, SERVER);
        let blob = t.blob(None);
        assert_eq!(t.crypt32("CertSaveStore", &[saved_store, 0x1_0001, 2, 2, blob, 0]), 1);
        let n = t.u32_at(blob);
        let room = t.room(n as usize);
        t.m().write_u64_at(blob + 8, room).unwrap();
        assert_eq!(t.crypt32("CertSaveStore", &[saved_store, 0x1_0001, 2, 2, blob, 0]), 1);
        let message = t.crypt32("CryptMsgOpenToDecode", &[0x1_0001, 0, 0, 0, 0, 0]);
        let ok = t.crypt32("CryptMsgUpdate", &[message, room, u64::from(n), 1]);
        let (size, count) = (t.put(&4u32.to_le_bytes()), t.room(4));
        let got = t.crypt32("CryptMsgGetParam", &[message, 11, 0, count, size]);
        lines.push(format!("decoded update={ok} certs={got}/{}", t.u32_at(count)));
        t.m().write_u32_at(size, 0).unwrap();
        if t.crypt32("CryptMsgGetParam", &[message, 12, 0, 0, size]) == 1 {
            let needed = t.u32_at(size);
            let cert = t.room(needed as usize);
            t.crypt32("CryptMsgGetParam", &[message, 12, 0, cert, size]);
            lines.push(format!("cert {needed} {}", hex(&t.bytes_at(cert, 8))));
        }
        lines
    });
    assert!(lines[0].starts_with("query 1 "), "{lines:?}");
    assert!(lines.iter().any(|l| l.starts_with("found otw 16 OTW Test Signer")), "{lines:?}");
}

#[test]
fn catalog_admins_and_hashes_above_4_gib_are_whole() {
    let drive = TestDir::drive("catadmin-high2157");
    std::fs::write(drive.join("cat2157.txt"), b"OTW catalog probe 2157\n").unwrap();
    both(|t| {
        let mut lines = Vec::new();
        let out = t.put(&[0xEE; 8]);
        let ok = wintrust(t, "CryptCATAdminAcquireContext", &[out, 0, 0]);
        let admin = t.ptr_at(out);
        lines.push(format!("acquire {ok} {}", t.place(admin)));
        let sha256 = t.wide("SHA256");
        let ok = wintrust(t, "CryptCATAdminAcquireContext2", &[out, 0, sha256, 0, 0]);
        let admin2 = t.ptr_at(out);
        lines.push(format!("acquire2 {ok} {}", t.place(admin2)));
        let path = t.text("C:\\cat2157.txt");
        let file = t.call("KERNEL32.dll", "CreateFileA", &[path, 0x8000_0000, 1, 0, 3, 0, 0]);
        let (size, hash) = (t.room(4), t.room(64));
        let ok = wintrust(t, "CryptCATAdminCalcHashFromFileHandle", &[file, size, 0, 0]);
        lines.push(format!("size-query {ok} {}", t.u32_at(size)));
        t.m().write_u32_at(size, 64).unwrap();
        let ok = wintrust(t, "CryptCATAdminCalcHashFromFileHandle", &[file, size, hash, 0]);
        let n = t.u32_at(size);
        lines.push(format!("sha1 {ok} {n} {}", hex(&t.bytes_at(hash, n as usize))));
        t.m().write_u32_at(size, 64).unwrap();
        let ok = wintrust(t, "CryptCATAdminCalcHashFromFileHandle2", &[admin2, file, size, hash, 0]);
        let n = t.u32_at(size);
        lines.push(format!("sha256 {ok} {n} {}", hex(&t.bytes_at(hash, n as usize))));
        for admin in [admin, admin2] {
            assert_eq!(wintrust(t, "CryptCATAdminReleaseContext", &[admin, 0]), 1);
        }
        t.call("KERNEL32.dll", "CloseHandle", &[file]);
        lines
    });
}

#[test]
fn verifying_a_file_above_4_gib_checks_its_handle_or_its_path() {
    let drive = TestDir::drive("wintrust-file-high3071");
    std::fs::write(drive.join("signed64.exe"), SIGNED64).unwrap();
    crate::win32::trust::trust_test_root();
    let lines = both(|t| {
        let mut lines = Vec::new();
        let guid = t.put(&ACTIONS[0]);
        let path = t.wide("C:\\signed64.exe");
        let file = t.call("KERNEL32.dll", "CreateFileW", &[path, 0x8000_0000, 1, 0, 3, 0x80, 0]);
        let f_size = layout(FILE_INFO, true).1 as u64;
        let d_size = layout(WINTRUST_DATA, true).1 as u64;

        let by_handle = t.structure(FILE_INFO, &[(0, f_size), (1, 0), (2, file)]);
        let data_handle = t.structure(WINTRUST_DATA, &[(0, d_size), (3, 2), (5, u64::from(WTD_CHOICE_FILE)), (6, by_handle)]);
        lines.push(format!("handle {:#x}", wintrust(t, "WinVerifyTrust", &[u64::MAX, guid, data_handle])));

        let by_path = t.structure(FILE_INFO, &[(0, f_size), (1, path), (2, u64::MAX)]);
        let data_path = t.structure(WINTRUST_DATA, &[(0, d_size), (3, 2), (5, u64::from(WTD_CHOICE_FILE)), (6, by_path)]);
        lines.push(format!("path {:#x}", wintrust(t, "WinVerifyTrust", &[u64::MAX, guid, data_path])));

        t.call("KERNEL32.dll", "CloseHandle", &[file]);
        lines
    });
    crate::win32::trust::TEST_ROOTS.with(|r| r.borrow_mut().clear());
    assert_eq!(lines, ["handle 0x0", "path 0x0"]);
}
