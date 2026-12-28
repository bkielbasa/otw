//! ACLs, descriptors, service SIDs and token calls against Windows'
//! answers to `ntdll2255 sec`, as a 32-bit and a 64-bit program call them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{answer, both, status, unicode, Sparse, ROUND2};
use crate::win32::{GuestMemory, GuestMemoryAt};

const ACL: u64 = 0x1_0000;
const OTHER: u64 = 0x1_1000;
const EVERYONE: u64 = 0x2_0000;
const MEDIUM: u64 = 0x2_0100;
const SD: u64 = 0x3_0000;
const RELATIVE: u64 = 0x3_1000;
const OUT: u64 = 0x4_0000;

fn hexes(m: &mut Sparse, va: u64, count: usize) -> String {
    m.read_bytes_at(va, count).unwrap().iter().map(|b| format!("{b:02X}")).collect()
}

fn sids(m: &mut Sparse) {
    m.write_bytes_at(EVERYONE, &[1, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0]).unwrap();
    m.write_bytes_at(MEDIUM, &[1, 1, 0, 0, 0, 0, 0, 16, 0, 0x20, 0, 0]).unwrap();
}

/// An empty ACL of `size` bytes.
fn acl(m: &mut Sparse, va: u64, size: u8) {
    m.write_bytes_at(va, &[0; 128]).unwrap();
    m.write_bytes_at(va, &[2, 0, size, 0, 0, 0, 0, 0]).unwrap();
}

fn count(m: &mut Sparse) -> u16 {
    m.read_u32_at(ACL + 4).unwrap() as u16
}

#[test]
fn aces_are_made_put_and_deleted_as_on_windows() {
    for (ctx, mut m, _) in both() {
        sids(&mut m);
        acl(&mut m, ACL, 64);
        let got = status(&ctx, &mut m, "RtlAddAccessDeniedAce", &[ACL, 2, 0x11, EVERYONE]);
        assert_eq!(format!("{got:08X} {}", hexes(&mut m, ACL, 28)), answer(ROUND2, "sec RtlAddAccessDeniedAce"));
        let got = status(&ctx, &mut m, "RtlAddAuditAccessAce", &[ACL, 2, 0x22, EVERYONE, 1, 0]);
        assert_eq!(format!("{got:08X} {}", hexes(&mut m, ACL + 28, 20)), answer(ROUND2, "sec RtlAddAuditAccessAce"));
        let got = status(&ctx, &mut m, "RtlAddAuditAccessAceEx", &[ACL, 2, 3, 0x22, EVERYONE, 0, 1]);
        assert_eq!(format!("{got:08X} count {}", count(&mut m)), answer(ROUND2, "sec RtlAddAuditAccessAceEx full"));
        for class in 0..4 {
            m.write_bytes_at(OUT, &[0x11; 12]).unwrap();
            let (length, class_) = if class == 3 { (8, 2) } else { (12, class) };
            let got = status(&ctx, &mut m, "RtlQueryInformationAcl", &[ACL, OUT, length, class_]);
            let words: Vec<String> = (0..3).map(|i| format!("{:X}", m.read_u32_at(OUT + 4 * i).unwrap())).collect();
            assert_eq!(format!("{got:08X} {}", words.join(" ")), answer(ROUND2, &format!("sec RtlQueryInformationAcl {class}")));
        }
        acl(&mut m, OTHER, 100);
        let got = status(&ctx, &mut m, "RtlAddAuditAccessAceEx", &[OTHER, 2, 3, 0x22, EVERYONE, 1, 1]);
        assert_eq!(format!("{got:08X} {}", hexes(&mut m, OTHER + 8, 20)), answer(ROUND2, "sec RtlAddAuditAccessAceEx"));
        let got = status(&ctx, &mut m, "RtlAddMandatoryAce", &[OTHER, 2, 0, MEDIUM, 0x11, 1]);
        assert_eq!(format!("{got:08X} {}", hexes(&mut m, OTHER + 28, 20)), answer(ROUND2, "sec RtlAddMandatoryAce"));
        let got = status(&ctx, &mut m, "RtlAddMandatoryAce", &[OTHER, 2, 0, MEDIUM, 0x12, 1]);
        assert_eq!(format!("{got:08X}"), answer(ROUND2, "sec RtlAddMandatoryAce type"));

        let (denied, audit, label) = (OUT + 0x100, OUT + 0x120, OTHER + 28);
        let first = m.read_bytes_at(ACL + 8, 40).unwrap();
        m.write_bytes_at(denied, &first[..20]).unwrap();
        m.write_bytes_at(audit, &first[20..]).unwrap();
        acl(&mut m, ACL, 72);
        let mut step = |name: &str, args: &[u64], line: &str| {
            let got = status(&ctx, &mut m, name, args);
            let aces = count(&mut m);
            let expected = answer(ROUND2, line);
            let mut ours = format!("{got:08X}");
            if expected.contains("count") {
                ours += &format!(" count {aces}");
            }
            if expected.contains("revision") {
                ours += &format!(" revision {}", m.read_u32_at(ACL).unwrap() as u8);
            }
            if expected.contains("masks") {
                ours += " masks";
                for ace in 0..u64::from(aces) {
                    ours += &format!(" {}", hexes(&mut m, ACL + 12 + 20 * ace, 1));
                }
            }
            assert_eq!(ours, expected, "{line}");
        };
        step("RtlAddAce", &[ACL, 2, 0, denied, 20], "sec RtlAddAce first");
        step("RtlAddAce", &[ACL, 2, 0, audit, 20], "sec RtlAddAce front");
        step("RtlAddAce", &[ACL, 2, 0xFFFF_FFFF, label, 20], "sec RtlAddAce end");
        step("RtlAddAce", &[ACL, 2, 0xFFFF_FFFF, label, 20], "sec RtlAddAce full");
        step("RtlDeleteAce", &[ACL, 1], "sec RtlDeleteAce");
        step("RtlAddAce", &[ACL, 2, 0xFFFF_FFFF, label, 19], "sec RtlAddAce badlength");
        step("RtlAddAce", &[ACL, 4, 9, label, 20], "sec RtlAddAce past");
        step("RtlDeleteAce", &[ACL, 5], "sec RtlDeleteAce past");
    }
}

#[test]
fn sids_masks_and_luids() {
    for (ctx, mut m, _) in both() {
        sids(&mut m);
        m.write_bytes_at(OUT, &[2, 1]).unwrap();
        m.write_bytes_at(OUT + 16, &[1, 16]).unwrap();
        let valid: Vec<String> = [EVERYONE, OUT, OUT + 16, 0].iter().map(|&sid| (status(&ctx, &mut m, "RtlValidSid", &[sid]) & 0xFF).to_string()).collect();
        assert_eq!(valid.join(" "), answer(ROUND2, "sec RtlValidSid"));
        for (index, right) in [1u32, 2, 4, 0xF].into_iter().enumerate() {
            m.write_u32_at(OUT + 32 + 4 * index as u64, right).unwrap();
        }
        m.write_u32_at(OUT, 0xC000_0100).unwrap();
        status(&ctx, &mut m, "RtlMapGenericMask", &[OUT, OUT + 32]);
        m.write_bytes_at(OUT + 64, &[5, 0, 0, 0, 6, 0, 0, 0]).unwrap();
        status(&ctx, &mut m, "RtlCopyLuid", &[OUT + 72, OUT + 64]);
        let ours = format!("{:X} luid {:X} {:X}", m.read_u32_at(OUT).unwrap(), m.read_u32_at(OUT + 72).unwrap(), m.read_u32_at(OUT + 76).unwrap());
        assert_eq!(ours, answer(ROUND2, "sec RtlMapGenericMask"));
        // Service SIDs, in any case of the name.
        m.write_u32_at(OUT, 0).unwrap();
        for (name, line, args) in [
            ("OtwProbe", "RtlCreateServiceSid size", vec![ACL, OUT + 8, OUT]), ("OtwProbe", "RtlCreateServiceSid", vec![ACL, OUT + 8, OUT]),
            ("oTWpROBE", "RtlCreateServiceSid", vec![ACL, OUT + 8, OUT]), ("OtwProbe", "RtlCreateVirtualAccountSid", vec![ACL, 90, OUT + 8, OUT]),
            ("", "RtlCreateServiceSid empty", vec![ACL, OUT + 8, OUT]),
        ] {
            unicode(&mut m, ACL, name);
            let got = status(&ctx, &mut m, line.split(' ').next().unwrap(), &args);
            let size = m.read_u32_at(OUT).unwrap();
            let mut ours = format!("{got:08X} {size}");
            if line.ends_with("empty") {
                ours += &format!(" {}", hexes(&mut m, OUT + 20, 8));
            } else if got == 0 {
                ours += &format!(" {}", hexes(&mut m, OUT + 8, size as usize));
            }
            assert_eq!(ours, answer(ROUND2, &format!("sec {line}")), "{name}");
        }
    }
}

#[test]
fn descriptors_change_form_as_on_windows() {
    for (ctx, mut m, _) in both() {
        let ptr = u64::from(m.1);
        sids(&mut m);
        acl(&mut m, ACL, 72);
        acl(&mut m, OTHER, 100);
        assert_eq!(status(&ctx, &mut m, "RtlCreateSecurityDescriptor", &[SD, 1]), 0);
        assert_eq!(status(&ctx, &mut m, "RtlLengthSecurityDescriptor", &[SD]) as u64, 5 * ptr);
        // (present, whether the SACL was left alone or the one given, defaulted)
        m.write_bytes_at(OUT, &[9; 32]).unwrap();
        let got = status(&ctx, &mut m, "RtlGetSaclSecurityDescriptor", &[SD, OUT, OUT + 8, OUT + 1]);
        let flags = m.read_bytes_at(OUT, 2).unwrap();
        assert_eq!(format!("{got:08X} {} {} {}", flags[0], u8::from(m.read_u32_at(OUT + 8) == Some(0x0909_0909)), flags[1]), answer(ROUND2, "sec RtlGetSaclSecurityDescriptor none"));
        let got = status(&ctx, &mut m, "RtlSetSaclSecurityDescriptor", &[SD, 1, OTHER, 1]);
        assert_eq!(format!("{got:08X} control {}", { let c = m.read_u32_at(SD).unwrap() >> 16; format!("{c:04X}") }), answer(ROUND2, "sec RtlSetSaclSecurityDescriptor"));
        let got = status(&ctx, &mut m, "RtlGetSaclSecurityDescriptor", &[SD, OUT, OUT + 8, OUT + 1]);
        let flags = m.read_bytes_at(OUT, 2).unwrap();
        assert_eq!(format!("{got:08X} {} {} {}", flags[0], u8::from(m.read_ptr_at(OUT + 8) == Some(OTHER)), flags[1]), answer(ROUND2, "sec RtlGetSaclSecurityDescriptor"));

        status(&ctx, &mut m, "RtlSetDaclSecurityDescriptor", &[SD, 1, ACL, 0]);
        status(&ctx, &mut m, "RtlSetOwnerSecurityDescriptor", &[SD, EVERYONE, 0]);
        status(&ctx, &mut m, "RtlSetGroupSecurityDescriptor", &[SD, MEDIUM, 1]);
        m.write_u32_at(OUT, 256).unwrap();
        let got = status(&ctx, &mut m, "RtlAbsoluteToSelfRelativeSD", &[SD, RELATIVE, OUT]);
        let length = status(&ctx, &mut m, "RtlLengthSecurityDescriptor", &[RELATIVE]);
        assert_eq!(format!("{got:08X} length {length} control {:04X}", m.read_u32_at(RELATIVE).unwrap() >> 16), answer(ROUND2, "sec relative"));
        let valid: Vec<String> = [(RELATIVE, 236, 0), (RELATIVE, 236, 7), (RELATIVE, 40, 0), (RELATIVE, 19, 0), (SD, 5 * ptr, 0)]
            .iter()
            .map(|&(sd, length, required)| (status(&ctx, &mut m, "RtlValidRelativeSecurityDescriptor", &[sd, length, required]) & 0xFF).to_string())
            .collect();
        assert_eq!(valid.join(" "), answer(ROUND2, "sec RtlValidRelativeSecurityDescriptor"));
        assert_eq!(format!("{:08X}", status(&ctx, &mut m, "RtlSetSaclSecurityDescriptor", &[RELATIVE, 1, OTHER, 1])), answer(ROUND2, "sec RtlSetSaclSecurityDescriptor relative"));

        // The five sizes, then the parts.
        let sizes = OUT + 0x40;
        m.write_bytes_at(sizes, &[0; 20]).unwrap();
        let out = OUT + 0x100;
        let args = |source: u64| [source, out, sizes, out + 0x100, sizes + 4, out + 0x200, sizes + 8, out + 0x300, sizes + 12, out + 0x400, sizes + 16];
        let got = status(&ctx, &mut m, "RtlSelfRelativeToAbsoluteSD", &args(RELATIVE));
        let needed: Vec<u32> = (0..5).map(|i| m.read_u32_at(sizes + 4 * i).unwrap()).collect();
        assert_eq!(format!("{got:08X} {} {} {} {} {}", u8::from(u64::from(needed[0]) == 5 * ptr), needed[1], needed[2], needed[3], needed[4]), answer(ROUND2, "sec RtlSelfRelativeToAbsoluteSD sizes"));
        let got = status(&ctx, &mut m, "RtlSelfRelativeToAbsoluteSD", &args(RELATIVE));
        let mut part = |slot: u64, at: u64| u8::from(m.read_ptr_at(out + slot * ptr) == Some(at));
        let parts = [part(4, out + 0x100), part(3, out + 0x200), part(1, out + 0x300), part(2, out + 0x400)].map(|p| p.to_string()).join(" ");
        assert_eq!(format!("{got:08X} control {:04X} {parts}", m.read_u32_at(out).unwrap() >> 16), answer(ROUND2, "sec RtlSelfRelativeToAbsoluteSD"));
        assert_eq!(m.read_bytes_at(out + 0x400, 12), m.read_bytes_at(MEDIUM, 12));
        m.write_u32_at(sizes + 12, 5).unwrap();
        let got = status(&ctx, &mut m, "RtlSelfRelativeToAbsoluteSD", &args(RELATIVE));
        assert_eq!(format!("{got:08X} {}", m.read_u32_at(sizes + 12).unwrap()), answer(ROUND2, "sec RtlSelfRelativeToAbsoluteSD short"));
        assert_eq!(format!("{:08X}", status(&ctx, &mut m, "RtlSelfRelativeToAbsoluteSD", &args(SD))), answer(ROUND2, "sec RtlSelfRelativeToAbsoluteSD absolute"));
    }
}

#[test]
fn tokens_are_copied_filtered_and_asked_natively() {
    const NOTIFY: u64 = 23;
    for (ctx, mut m, _) in both() {
        let ptr = u64::from(m.1);
        sids(&mut m);
        // (A Windows 95 program has no tokens.)
        ctx.shared.borrow_mut().needs_nt = true;
        assert_eq!(status(&ctx, &mut m, "NtOpenProcessToken", &[if ptr == 8 { u64::MAX } else { 0xFFFF_FFFF }, 0xF01FF, OUT]), 0);
        let token = m.read_ptr_at(OUT).unwrap();
        // OBJECT_ATTRIBUTES with a quality of service: identification.
        let (attributes, quality) = (OUT + 0x100, OUT + 0x180);
        m.write_bytes_at(attributes, &[0; 64]).unwrap();
        m.write_bytes_at(quality, &[12, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0]).unwrap();
        let mut copy = |quality: u64| {
            m.write_ptr_at(attributes + 5 * ptr, quality).unwrap();
            let got = status(&ctx, &mut m, "NtDuplicateToken", &[token, 0xF01FF, attributes, 0, 2, OUT + 8]);
            let new = m.read_ptr_at(OUT + 8).unwrap();
            // TokenType (8) and TokenImpersonationLevel (9).
            let info = [8u64, 9].map(|class| {
                assert_eq!(status(&ctx, &mut m, "NtQueryInformationToken", &[new, class, OUT + 16, 4, OUT + 20]), 0);
                m.read_u32_at(OUT + 16).unwrap()
            });
            (got, info)
        };
        let (got, [kind, level]) = copy(quality);
        assert_eq!(format!("{got:08X} type {kind} level {level}"), answer(ROUND2, "sec NtDuplicateToken"));
        let (got, [_, level]) = copy(0);
        assert_eq!(format!("{got:08X} level {level}"), answer(ROUND2, "sec NtDuplicateToken noquality"));
        assert_eq!(format!("{:08X}", status(&ctx, &mut m, "NtDuplicateToken", &[token, 0, 0, 0, 3, OUT + 8])), answer(ROUND2, "sec NtDuplicateToken type"));
        assert_eq!(format!("{:08X}", status(&ctx, &mut m, "NtDuplicateToken", &[0x7770, 0, 0, 0, 1, OUT + 8])), answer(ROUND2, "sec NtDuplicateToken handle"));

        // One privilege, which has to be there: SeChangeNotifyPrivilege.
        m.write_bytes_at(OUT + 32, &[1, 0, 0, 0, 1, 0, 0, 0, NOTIFY as u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]).unwrap();
        let got = status(&ctx, &mut m, "NtPrivilegeCheck", &[token, OUT + 32, OUT + 64]);
        let ours = format!("{got:08X} {} attributes {:X}", m.read_bytes_at(OUT + 64, 1).unwrap()[0], m.read_u32_at(OUT + 48).unwrap());
        assert_eq!(ours, answer(ROUND2, "sec NtPrivilegeCheck primary"));
        m.write_u32_at(OUT + 40, 99).unwrap();
        assert_eq!(status(&ctx, &mut m, "NtPrivilegeCheck", &[token, OUT + 32, OUT + 64]), 0);
        assert_eq!(m.read_bytes_at(OUT + 64, 1).unwrap(), [0], "one it has not");

        m.write_bytes_at(OUT + 64, &[9]).unwrap();
        let got = status(&ctx, &mut m, "RtlAdjustPrivilege", &[NOTIFY, 1, 0, OUT + 64]);
        let was = m.read_bytes_at(OUT + 64, 1).unwrap()[0];
        assert!(answer(ROUND2, "sec RtlAdjustPrivilege notify").starts_with(&format!("{got:08X} {was} off")));
        m.write_bytes_at(OUT + 64, &[9]).unwrap();
        let got = status(&ctx, &mut m, "RtlAdjustPrivilege", &[NOTIFY, 1, 1, OUT + 64]);
        assert_eq!(format!("{got:08X} {}", m.read_bytes_at(OUT + 64, 1).unwrap()[0]), answer(ROUND2, "sec RtlAdjustPrivilege thread"));

        // Everyone to be denied only: no member any more.
        let groups = OUT + 0x200;
        m.write_u32_at(groups, 1).unwrap();
        m.write_ptr_at(groups + ptr, EVERYONE).unwrap();
        m.write_u32_at(groups + 2 * ptr, 0).unwrap();
        assert_eq!(status(&ctx, &mut m, "NtFilterToken", &[token, 1, groups, 0, 0, OUT + 8]), 0);
        let filtered = m.read_ptr_at(OUT + 8).unwrap();
        for (whose, expected) in [(0, 1), (filtered, 0)] {
            assert_eq!(status(&ctx, &mut m, "RtlCheckTokenMembership", &[whose, EVERYONE, OUT + 64]), 0);
            assert_eq!(m.read_bytes_at(OUT + 64, 1).unwrap(), [expected]);
        }
        assert_eq!(status(&ctx, &mut m, "RtlImpersonateSelf", &[2]), 0);
        assert_eq!(status(&ctx, &mut m, "RtlAdjustPrivilege", &[NOTIFY, 1, 1, OUT + 64]), 0, "the thread has a token now");
    }
}
