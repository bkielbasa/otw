//! CRYPT32's OID information (CryptFindOIDInfo, CryptEnumOIDInfo,
//! CertOIDToAlgId, CertAlgIdToOID), which IE5's CryptoAPI DLLs ask to
//! turn an algorithm's OID into its ALG_ID and back (#431).
//!
//! The table is the algorithms Windows lists with an ALG_ID CryptoAPI
//! knows, in Windows' order, with the ALG_IDs and extra values Windows
//! gives (measured with scripts/windows-oracle/crypt431.c on Windows
//! 10.0.26100 and Server 2022). A program gets pointers to
//! CRYPT_OID_INFO structures it may keep: they are built once in the
//! process's memory.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

#[cfg(test)]
use crate::win32::nt6::read_text;
use crate::win32::{nt6::read_text_at, ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

/// CRYPT_OID_INFO's groups.
pub const HASH: u32 = 1;
pub const ENCRYPT: u32 = 2;
pub const PUBKEY: u32 = 3;
pub const SIGN: u32 = 4;

/// An ALG_ID Windows gives algorithms only CNG has.
const CNG_ONLY: u32 = 0xFFFF_FFFF;
/// CRYPT_OID_NO_NULL_ALGORITHM_PARA_FLAG, in a key's or signature's extra.
const NO_NULL_PARA: u32 = 4;

/// One algorithm: group, OID, name, ALG_ID and extra values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    pub group: u32,
    pub oid: &'static str,
    pub name: &'static str,
    pub algid: u32,
    pub extra: &'static [u32],
}

const fn info(group: u32, oid: &'static str, name: &'static str, algid: u32, extra: &'static [u32]) -> Info {
    Info { group, oid, name, algid, extra }
}

pub const TABLE: &[Info] = &[
    info(HASH, "1.3.14.3.2.26", "sha1", 0x8004, &[]),
    info(HASH, "1.2.840.113549.2.5", "md5", 0x8003, &[]),
    info(HASH, "1.2.840.113549.2.4", "md4", 0x8002, &[]),
    info(HASH, "1.2.840.113549.2.2", "md2", 0x8001, &[]),
    info(HASH, "2.16.840.1.101.3.4.2.1", "sha256", CNG_ONLY, &[]),
    info(HASH, "2.16.840.1.101.3.4.2.2", "sha384", CNG_ONLY, &[]),
    info(HASH, "2.16.840.1.101.3.4.2.3", "sha512", CNG_ONLY, &[]),
    info(ENCRYPT, "1.3.14.3.2.7", "des", 0x6601, &[]),
    info(ENCRYPT, "1.2.840.113549.3.7", "3des", 0x6603, &[]),
    info(ENCRYPT, "1.2.840.113549.3.2", "rc2", 0x6602, &[]),
    info(ENCRYPT, "1.2.840.113549.3.4", "rc4", 0x6801, &[]),
    info(PUBKEY, "1.2.840.113549.1.1.1", "RSA", 0xA400, &[]),
    info(PUBKEY, "1.2.840.10040.4.1", "DSA", 0x2200, &[NO_NULL_PARA]),
    info(PUBKEY, "1.2.840.10046.2.1", "DH", 0xAA01, &[NO_NULL_PARA]),
    info(PUBKEY, "1.2.840.113549.1.1.1", "RSA", 0x2400, &[]),
    info(PUBKEY, "1.3.14.3.2.12", "DSA", 0x2200, &[NO_NULL_PARA]),
    info(PUBKEY, "1.2.840.113549.1.3.1", "DH", 0xAA01, &[NO_NULL_PARA]),
    info(SIGN, "1.2.840.113549.1.1.5", "sha1RSA", 0x8004, &[0x2400]),
    info(SIGN, "1.2.840.113549.1.1.4", "md5RSA", 0x8003, &[0x2400]),
    info(SIGN, "1.2.840.10040.4.3", "sha1DSA", 0x8004, &[0x2200, NO_NULL_PARA]),
    info(SIGN, "1.3.14.3.2.29", "sha1RSA", 0x8004, &[0x2400]),
    info(SIGN, "1.3.14.3.2.3", "md5RSA", 0x8003, &[0x2400]),
    info(SIGN, "1.2.840.113549.1.1.2", "md2RSA", 0x8001, &[0x2400]),
    info(SIGN, "1.2.840.113549.1.1.3", "md4RSA", 0x8002, &[0x2400]),
    info(SIGN, "1.3.14.3.2.13", "sha1DSA", 0x8004, &[0x2200, NO_NULL_PARA]),
    info(SIGN, "1.3.14.3.2.27", "dsaSHA1", 0x8004, &[0x2200, NO_NULL_PARA]),
    info(SIGN, "1.2.840.113549.1.1.11", "sha256RSA", CNG_ONLY, &[0x2400]),
    info(SIGN, "1.2.840.113549.1.1.12", "sha384RSA", CNG_ONLY, &[0x2400]),
    info(SIGN, "1.2.840.113549.1.1.13", "sha512RSA", CNG_ONLY, &[0x2400]),
];

/// What CryptFindOIDInfo looks for (its key types 1 to 4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    Oid(String),
    /// Matched in any case.
    Name(String),
    Algid(u32),
    /// A signature's hash and public-key ALG_IDs.
    Sign(u32, u32),
}

/// The first algorithm of `group` (0: any) with `key`.
pub fn find(key: &Key, group: u32) -> Option<usize> {
    TABLE.iter().position(|info| {
        (group == 0 || info.group == group)
            && match key {
                Key::Oid(oid) => info.oid == oid,
                Key::Name(name) => info.name.eq_ignore_ascii_case(name),
                Key::Algid(algid) => info.algid == *algid,
                Key::Sign(hash, public) => info.group == SIGN && info.algid == *hash && info.extra.first() == Some(public),
            }
    })
}

/// CRYPT_OID_INFO's size in a 32-bit process.
pub const INFO_SIZE: u32 = 28;
/// CRYPT_OID_INFO's size in a 64-bit process: its pointers 8 bytes on
/// their alignment (cbSize, 4 of padding, pszOID @8, pwszName @16,
/// dwGroupId @24, dwValue @28, ExtraInfo {cbData @32, 4 of padding,
/// pbData @40}), #2157.
pub const INFO_SIZE_64: u32 = 48;

/// CRYPT_OID_INFO's field offsets (cbSize, pszOID, pwszName, dwGroupId,
/// dwValue, ExtraInfo.cbData, ExtraInfo.pbData) and its size, for a 32-
/// or a 64-bit process.
pub fn info_layout(wide: bool) -> ([u32; 7], u32) {
    if wide {
        ([0, 8, 16, 24, 28, 32, 40], INFO_SIZE_64)
    } else {
        ([0, 4, 8, 12, 16, 20, 24], INFO_SIZE)
    }
}

/// The process's CRYPT_OID_INFO structures, one per row of the table.
#[derive(Debug, Default)]
pub struct OidInfos {
    pub at: Vec<u32>,
}

/// The table in the process's memory, built at the first call: each
/// CRYPT_OID_INFO {cbSize, pszOID, pwszName, dwGroupId, dwValue,
/// ExtraInfo {cbData, pbData}}, laid out for the program's width, with its
/// strings and extra values after it.
fn infos(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Vec<u32> {
    let made = ctx.shared.borrow().ext.get::<OidInfos>().at.clone();
    if !made.is_empty() {
        return made;
    }
    let wide = memory.ptr_size() == 8;
    let (offsets, info_size) = info_layout(wide);
    let mut at = Vec::new();
    for info in TABLE {
        let name: Vec<u8> = info.name.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        let size = info_size + info.oid.len() as u32 + 1 + name.len() as u32 + 4 * info.extra.len() as u32 + 4;
        let base = crate::win32::nt6::alloc(ctx, size);
        if base == 0 {
            return Vec::new();
        }
        let oid = base + info_size;
        let name_at = (oid + info.oid.len() as u32 + 1 + 1) & !1;
        let extra = (name_at + name.len() as u32 + 3) & !3;
        let _ = memory.write_bytes(oid, &[info.oid.as_bytes(), &[0]].concat());
        let _ = memory.write_bytes(name_at, &name);
        for (i, value) in info.extra.iter().enumerate() {
            let _ = memory.write_u32(extra + 4 * i as u32, *value);
        }
        let extra_size = 4 * info.extra.len() as u32;
        let fields = [info_size, oid, name_at, info.group, info.algid, extra_size, if extra_size == 0 { 0 } else { extra }];
        // The pointers (pszOID, pwszName, pbData) of the program's width.
        for (i, value) in fields.iter().enumerate() {
            let field = base + offsets[i];
            if matches!(i, 1 | 2 | 6) {
                let _ = memory.write_ptr(field, u64::from(*value));
            } else {
                let _ = memory.write_u32(field, *value);
            }
        }
        at.push(base);
    }
    ctx.shared.borrow_mut().ext.get_mut::<OidInfos>().at = at.clone();
    at
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CryptFindOIDInfo" => 3,
        "CryptEnumOIDInfo" => 4,
        "CertOIDToAlgId" | "CertAlgIdToOID" => 1,
        _ => return None,
    })
}

/// An OID argument: text, or a number below 0x10000 (no algorithm's).
fn oid_arg(memory: &mut dyn GuestMemory, va: u64) -> Option<String> {
    (va >= 0x1_0000).then(|| read_text_at(memory, va, false))
}

/// The keys, OIDs, callback and its argument are a 64-bit program's whole
/// (#2157); the CRYPT_OID_INFO structures are OTW's, below 4 GiB.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let w = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    let done = |value: u32| Some(ApiOutcome::new(value, count));
    match name {
        // (key type, key, group): the algorithm's CRYPT_OID_INFO, or NULL.
        "CryptFindOIDInfo" => {
            let (kind, at, group) = (args[0], w(1), args[2] & 0xFFFF);
            let key = match kind {
                1 => oid_arg(memory, at).map(Key::Oid),
                2 if at != 0 => Some(Key::Name(read_text_at(memory, at, true))),
                3 => memory.read_u32_at(at).map(Key::Algid),
                4 => memory.read_u32_at(at).zip(memory.read_u32_at(at + 4)).map(|(hash, public)| Key::Sign(hash, public)),
                _ => None,
            };
            match key.as_ref().and_then(|key| find(key, group)) {
                Some(row) => done(infos(ctx, memory).get(row).copied().unwrap_or(0)),
                None => {
                    // An OID it does not know: ERROR_FILE_NOT_FOUND (the
                    // others leave the error as it was).
                    if kind == 1 {
                        ctx.shared.borrow_mut().last_error = 2;
                    }
                    done(0)
                }
            }
        }
        // (group, flags, argument, callback(info, argument)): each
        // algorithm of the group (0: all) until the callback says FALSE.
        "CryptEnumOIDInfo" => {
            let (group, argument, callback) = (args[0] & 0xFFFF, w(2), w(3));
            let at = infos(ctx, memory);
            for (row, info) in TABLE.iter().enumerate() {
                if group != 0 && info.group != group {
                    continue;
                }
                let info_at = u64::from(at.get(row).copied().unwrap_or(0));
                let go_on = memory.call_guest_at(callback, &[info_at, argument]).unwrap_or(0);
                if go_on == 0 {
                    return done(0);
                }
            }
            done(1)
        }
        // (OID): its ALG_ID, 0 for one it does not know.
        "CertOIDToAlgId" => {
            let row = oid_arg(memory, w(0)).and_then(|oid| find(&Key::Oid(oid), 0));
            done(row.map_or(0, |row| TABLE[row].algid))
        }
        // (ALG_ID): the OID of its first algorithm (the pszOID of OTW's
        // structure, of the program's width), NULL for none.
        "CertAlgIdToOID" => match find(&Key::Algid(args[0]), 0) {
            Some(row) => {
                let info = infos(ctx, memory).get(row).copied().unwrap_or(0);
                let oid_at = info_layout(memory.ptr_size() == 8).0[1];
                done(if info == 0 { 0 } else { memory.read_ptr(info + oid_at).unwrap_or(0) as u32 })
            }
            None => done(0),
        },
        _ => None,
    }
}

#[cfg(test)]
#[path = "crypt32_oid_high_tests.rs"]
mod high_tests;

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::nt6::testing::{call32, x86, Calls, Sparse};

    #[test]
    fn lookups_find_what_windows_finds() {
        // Each as Windows answered (scripts/windows-oracle/crypt431.c).
        let row = |key: Key, group: u32| find(&key, group).map(|row| TABLE[row]);
        assert_eq!(row(Key::Oid("1.3.14.3.2.26".into()), 0).unwrap().name, "sha1");
        assert_eq!(row(Key::Oid("1.2.840.113549.1.1.1".into()), 0).unwrap().algid, 0xA400);
        assert_eq!(row(Key::Oid("1.2.3.4.5".into()), 0), None);
        // An ALG_ID of any group: the hash, before the signatures with it.
        assert_eq!(row(Key::Algid(0x8004), 0).unwrap().oid, "1.3.14.3.2.26");
        assert_eq!(row(Key::Algid(0x8004), SIGN).unwrap().oid, "1.2.840.113549.1.1.5");
        assert_eq!(row(Key::Algid(0x8004), ENCRYPT), None);
        assert_eq!(row(Key::Algid(0x2400), 0).unwrap().oid, "1.2.840.113549.1.1.1");
        assert_eq!(row(Key::Algid(0x2200), 0).unwrap().extra, [NO_NULL_PARA]);
        assert_eq!(row(Key::Algid(0x800C), 0), None, "SHA-256 is CNG's only");
        // Names in any case.
        assert_eq!(row(Key::Name("SHA1".into()), 0).unwrap().oid, "1.3.14.3.2.26");
        assert_eq!(row(Key::Name("sha1DSA".into()), 0).unwrap().extra, [0x2200, NO_NULL_PARA]);
        assert_eq!(row(Key::Name("nothing".into()), 0), None);
        // Signatures by hash and public key.
        assert_eq!(row(Key::Sign(0x8003, 0x2400), 0).unwrap().name, "md5RSA");
        assert_eq!(row(Key::Sign(0x8004, 0x2200), 0).unwrap().oid, "1.2.840.10040.4.3");
        assert_eq!(row(Key::Sign(0x8004, 0xA400), 0), None);
    }

    const OID: u32 = 0x0001_0000;
    const OUT: u32 = 0x0001_1000;

    #[test]
    fn the_calls_give_the_programs_structures() {
        let (ctx, mut m) = x86();
        let _ = m.write_bytes(OID, b"1.2.840.10040.4.3\0");
        let info = call32(&ctx, &mut m, "CRYPT32.dll", "CryptFindOIDInfo", &[1, OID, 0]) as u32;
        assert_ne!(info, 0);
        let field = |m: &mut Sparse, i: u32| m.read_u32(info + 4 * i).unwrap();
        assert_eq!(field(&mut m, 0), INFO_SIZE);
        let oid = field(&mut m, 1);
        assert_eq!(read_text(&mut m, oid, false), "1.2.840.10040.4.3");
        let name = field(&mut m, 2);
        assert_eq!(read_text(&mut m, name, true), "sha1DSA");
        assert_eq!([field(&mut m, 3), field(&mut m, 4), field(&mut m, 5)], [SIGN, 0x8004, 8]);
        let extra = field(&mut m, 6);
        assert_eq!([m.read_u32(extra).unwrap(), m.read_u32(extra + 4).unwrap()], [0x2200, NO_NULL_PARA]);
        // The same structure each time.
        assert_eq!(call32(&ctx, &mut m, "CRYPT32.dll", "CryptFindOIDInfo", &[1, OID, 0]) as u32, info);
        // Not found: NULL and ERROR_FILE_NOT_FOUND.
        let _ = m.write_bytes(OID, b"1.2.3.4.5\0");
        assert_eq!(call32(&ctx, &mut m, "CRYPT32.dll", "CryptFindOIDInfo", &[1, OID, 0]), 0);
        assert_eq!(ctx.shared.borrow().last_error, 2);
        // By ALG_ID and by signature key.
        let _ = m.write_u32(OUT, 0x6603);
        let des3 = call32(&ctx, &mut m, "CRYPT32.dll", "CryptFindOIDInfo", &[3, OUT, 0]) as u32;
        let oid = m.read_u32(des3 + 4).unwrap();
        assert_eq!(read_text(&mut m, oid, false), "1.2.840.113549.3.7");
        let _ = m.write_u32(OUT + 4, 0x2400);
        let _ = m.write_u32(OUT, 0x8003);
        let md5rsa = call32(&ctx, &mut m, "CRYPT32.dll", "CryptFindOIDInfo", &[4, OUT, 0]) as u32;
        assert_eq!(m.read_u32(md5rsa + 16).unwrap(), 0x8003);

        // CertOIDToAlgId and CertAlgIdToOID.
        let _ = m.write_bytes(OID, b"1.2.840.113549.1.1.5\0");
        assert_eq!(call32(&ctx, &mut m, "CRYPT32.dll", "CertOIDToAlgId", &[OID]), 0x8004);
        let _ = m.write_bytes(OID, b"1.2.3.4.5\0");
        assert_eq!(call32(&ctx, &mut m, "CRYPT32.dll", "CertOIDToAlgId", &[OID]), 0);
        let oid = call32(&ctx, &mut m, "CRYPT32.dll", "CertAlgIdToOID", &[0x2200]) as u32;
        assert_eq!(read_text(&mut m, oid, false), "1.2.840.10040.4.1");
        assert_eq!(call32(&ctx, &mut m, "CRYPT32.dll", "CertAlgIdToOID", &[0x1234]), 0);
    }

    #[test]
    fn enumerating_a_group_until_the_program_stops() {
        const CALLBACK: u32 = 0x4000_0000;
        let ctx = ApiContext::default();
        let mut m = Calls::new(Sparse::new(4));
        m.result = 1;
        assert_eq!(crate::win32::cryptapi::dispatch_for(&ctx, &mut m, "CRYPT32.dll", "CryptEnumOIDInfo", &[ENCRYPT, 0, 0x77, CALLBACK]).unwrap().value, 1);
        let names: Vec<String> = m
            .calls
            .clone()
            .into_iter()
            .map(|(function, args)| {
                assert_eq!((function, args[1]), (u64::from(CALLBACK), 0x77));
                let name = m.read_u32(args[0] as u32 + 8).unwrap();
                read_text(&mut m, name, true)
            })
            .collect();
        assert_eq!(names, ["des", "3des", "rc2", "rc4"]);
        // All groups; a FALSE stops it at the first.
        assert_eq!(m.calls.len(), 4);
        m.calls.clear();
        m.result = 0;
        assert_eq!(crate::win32::cryptapi::dispatch_for(&ctx, &mut m, "CRYPT32.dll", "CryptEnumOIDInfo", &[0, 0, 0, CALLBACK]).unwrap().value, 0);
        assert_eq!(m.calls.len(), 1);
    }
}
