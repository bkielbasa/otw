//! Security descriptors as programs hold them: where the owner, the
//! group and the access lists are, in either layout Windows uses.
//!
//! A self-relative descriptor (SE_SELF_RELATIVE) keeps everything in one
//! block, the parts at offsets from its start; an absolute one holds
//! pointers, laid out for the process's pointer size:
//!
//! ```text
//! revision u8, sbz1 u8, control u16, then
//!   self-relative:  owner u32, group u32, sacl u32, dacl u32  (offsets)
//!   absolute 32:    owner, group, sacl, dacl                  (4-byte pointers)
//!   absolute 64:    4 bytes padding, owner, group, sacl, dacl (8-byte pointers)
//! ```

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::sid::Sid;

pub const SE_OWNER_DEFAULTED: u16 = 0x0001;
pub const SE_GROUP_DEFAULTED: u16 = 0x0002;
pub const SE_DACL_PRESENT: u16 = 0x0004;
pub const SE_DACL_DEFAULTED: u16 = 0x0008;
pub const SE_SACL_PRESENT: u16 = 0x0010;
pub const SE_SACL_DEFAULTED: u16 = 0x0020;
/// The DACL's inherited entries are to be worked out (SetFileSecurity
/// with it asks for what SetNamedSecurityInfo does).
pub const SE_DACL_AUTO_INHERIT_REQ: u16 = 0x0100;
/// The DACL (SACL) was set up for automatic inheritance: what it hands
/// down is marked INHERITED in what inherits it.
pub const SE_DACL_AUTO_INHERITED: u16 = 0x0400;
pub const SE_SACL_AUTO_INHERITED: u16 = 0x0800;
/// Nothing is inherited into the DACL (SACL).
pub const SE_DACL_PROTECTED: u16 = 0x1000;
pub const SE_SACL_PROTECTED: u16 = 0x2000;
pub const SE_SELF_RELATIVE: u16 = 0x8000;

/// SECURITY_INFORMATION bits.
pub const OWNER_SECURITY_INFORMATION: u32 = 0x1;
pub const GROUP_SECURITY_INFORMATION: u32 = 0x2;
pub const DACL_SECURITY_INFORMATION: u32 = 0x4;
pub const SACL_SECURITY_INFORMATION: u32 = 0x8;
/// The mandatory label (a SACL holding only it).
pub const LABEL_SECURITY_INFORMATION: u32 = 0x10;

/// Where a descriptor's parts are (addresses; 0 for none), and its control.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Parts {
    pub revision: u8,
    pub control: u16,
    pub owner: u64,
    pub group: u64,
    pub sacl: u64,
    pub dacl: u64,
}

/// The parts of the descriptor whose first 40 bytes (or fewer, for a
/// short one) are `head`, at `address`, in a process with 8-byte pointers
/// if `ptr64`. None if it is not a descriptor (revision 1).
pub fn parts(head: &[u8], address: u64, ptr64: bool) -> Option<Parts> {
    let revision = *head.first()?;
    if revision != 1 {
        return None;
    }
    let control = u16::from_le_bytes([*head.get(2)?, *head.get(3)?]);
    let u32_at = |at: usize| head.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as u64);
    let u64_at = |at: usize| head.get(at..at + 8).map(|b| u64::from_le_bytes(b.try_into().unwrap()));
    let [owner, group, sacl, dacl] = if control & SE_SELF_RELATIVE != 0 {
        let at = |offset: u64| if offset == 0 { 0 } else { address + offset };
        [at(u32_at(4)?), at(u32_at(8)?), at(u32_at(12)?), at(u32_at(16)?)]
    } else if ptr64 {
        [u64_at(8)?, u64_at(16)?, u64_at(24)?, u64_at(32)?]
    } else {
        [u32_at(4)?, u32_at(8)?, u32_at(12)?, u32_at(16)?]
    };
    Some(Parts { revision, control, owner, group, sacl, dacl })
}

/// An ACL's size (AclSize, at offset 2).
fn acl_size(acl: &[u8]) -> u32 {
    acl.get(2..4).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]) as u32)
}

/// A self-relative descriptor with `owner`, `group` and, if `dacl` says
/// so, a DACL: Some(acl bytes), or Some(empty) for a NULL DACL (everyone
/// may do everything), None for no DACL information.
pub fn self_relative(owner: Option<&Sid>, group: Option<&Sid>, dacl: Option<&[u8]>) -> Vec<u8> {
    build(owner, group, None, dacl, 0)
}

/// A self-relative descriptor, as [`self_relative`], with a SACL too
/// (Some: present, its bytes) and more `control` bits (SE_DACL_PROTECTED,
/// SE_DACL_AUTO_INHERITED, SE_SACL_AUTO_INHERITED). Its parts are laid
/// out as Windows lays them: the SACL, the DACL, the owner, the group.
pub fn build(owner: Option<&Sid>, group: Option<&Sid>, sacl: Option<&[u8]>, dacl: Option<&[u8]>, control: u16) -> Vec<u8> {
    let mut control = control | SE_SELF_RELATIVE;
    let mut bytes = vec![1u8, 0, 0, 0];
    bytes.extend_from_slice(&[0u8; 16]);
    let put = |bytes: &mut Vec<u8>, field: usize, part: &[u8]| {
        let offset = bytes.len() as u32;
        bytes[field..field + 4].copy_from_slice(&offset.to_le_bytes());
        bytes.extend_from_slice(part);
    };
    if let Some(sacl) = sacl {
        control |= SE_SACL_PRESENT;
        if !sacl.is_empty() {
            put(&mut bytes, 12, sacl);
        }
    }
    if let Some(dacl) = dacl {
        control |= SE_DACL_PRESENT;
        if !dacl.is_empty() {
            put(&mut bytes, 16, dacl);
        }
    }
    if let Some(owner) = owner {
        put(&mut bytes, 4, &owner.to_bytes());
    }
    if let Some(group) = group {
        put(&mut bytes, 8, &group.to_bytes());
    }
    bytes[2..4].copy_from_slice(&control.to_le_bytes());
    bytes
}

/// GetSecurityDescriptorLength: the bytes a self-relative copy takes
/// (`sid_length` and `acl` read the parts at an address).
pub fn length(parts: &Parts, sid_length: impl Fn(u64) -> u32, acl: impl Fn(u64) -> Vec<u8>) -> u32 {
    let mut total = 20;
    for sid in [parts.owner, parts.group] {
        if sid != 0 {
            total += sid_length(sid);
        }
    }
    if parts.control & SE_SACL_PRESENT != 0 && parts.sacl != 0 {
        total += acl_size(&acl(parts.sacl));
    }
    if parts.control & SE_DACL_PRESENT != 0 && parts.dacl != 0 {
        total += acl_size(&acl(parts.dacl));
    }
    total
}

/// SDDL's two-letter names for SIDs, as ConvertSecurityDescriptorTo
/// StringSecurityDescriptor writes them.
const SID_ALIASES: &[(&str, &str)] = &[
    ("BA", super::sid::ADMINISTRATORS),
    ("BU", super::sid::USERS),
    ("WD", super::sid::EVERYONE),
    ("AU", super::sid::AUTHENTICATED_USERS),
    ("IU", super::sid::INTERACTIVE),
    ("SY", super::sid::LOCAL_SYSTEM),
    ("RC", super::sid::RESTRICTED),
    ("CO", "S-1-3-0"),
    ("CG", "S-1-3-1"),
    ("SU", "S-1-5-6"),
    ("AN", "S-1-5-7"),
    ("LS", "S-1-5-19"),
    ("NS", "S-1-5-20"),
    ("PU", "S-1-5-32-547"),
    ("BG", "S-1-5-32-546"),
    ("AC", super::sid::ALL_APP_PACKAGES),
    ("LW", super::sid::LOW_INTEGRITY),
    ("ME", super::sid::MEDIUM_INTEGRITY),
    ("HI", super::sid::HIGH_INTEGRITY),
    ("SI", super::sid::SYSTEM_INTEGRITY),
    // The rest Windows Server 2025 knows (testdata/sddl1913-windows.txt;
    // LA and LG, the machine's own accounts, are left out). OWNER RIGHTS
    // first: CPython's `os.mkdir(path, 0o700)` (tempfile.mkdtemp) gives
    // the owner, SYSTEM and Administrators the folder (#1913).
    ("OW", "S-1-3-4"),
    ("NU", "S-1-5-2"),
    ("ED", "S-1-5-9"),
    ("PS", "S-1-5-10"),
    ("WR", "S-1-5-33"),
    ("AO", "S-1-5-32-548"),
    ("SO", "S-1-5-32-549"),
    ("PO", "S-1-5-32-550"),
    ("BO", "S-1-5-32-551"),
    ("RE", "S-1-5-32-552"),
    ("RU", "S-1-5-32-554"),
    ("RD", "S-1-5-32-555"),
    ("NO", "S-1-5-32-556"),
    ("MU", "S-1-5-32-558"),
    ("LU", "S-1-5-32-559"),
    ("IS", "S-1-5-32-568"),
    ("CY", "S-1-5-32-569"),
    ("ER", "S-1-5-32-573"),
    ("CD", "S-1-5-32-574"),
    ("RA", "S-1-5-32-575"),
    ("ES", "S-1-5-32-576"),
    ("MS", "S-1-5-32-577"),
    ("HA", "S-1-5-32-578"),
    ("AA", "S-1-5-32-579"),
    ("RM", "S-1-5-32-580"),
    ("HO", "S-1-5-32-584"),
    ("SH", "S-1-5-32-585"),
    ("UD", "S-1-5-84-0-0-0-0-0"),
    ("MP", "S-1-16-8448"),
    ("AS", "S-1-18-1"),
    ("SS", "S-1-18-2"),
];

/// The SID an SDDL string names: an alias (`BA`, `SY`, ...) or `S-1-...`.
fn sddl_sid(text: &str) -> Option<Sid> {
    let full = SID_ALIASES.iter().find(|(alias, _)| *alias == text).map_or(text, |(_, sid)| sid);
    Sid::parse(full)
}

/// A SID as SDDL writes it: its alias, or `S-1-...`.
fn sid_sddl(sid: &Sid) -> String {
    let text = sid.to_string();
    SID_ALIASES.iter().find(|(_, full)| *full == text).map_or(text, |(alias, _)| alias.to_string())
}

/// Two-letter rights, by bit (lowest first, the order SDDL writes them).
const RIGHT_LETTERS: &[(&str, u32)] = &[
    ("CC", 0x1),
    ("DC", 0x2),
    ("LC", 0x4),
    ("SW", 0x8),
    ("RP", 0x10),
    ("WP", 0x20),
    ("DT", 0x40),
    ("LO", 0x80),
    ("CR", 0x100),
    ("SD", 0x0001_0000),
    ("RC", 0x0002_0000),
    ("WD", 0x0004_0000),
    ("WO", 0x0008_0000),
    ("GA", 0x1000_0000),
    ("GX", 0x2000_0000),
    ("GW", 0x4000_0000),
    ("GR", 0x8000_0000),
];

/// Whole masks SDDL has a name for (KR and KX are the same mask: KR).
const RIGHT_WORDS: &[(&str, u32)] = &[
    ("FA", 0x001F_01FF),
    ("FR", 0x0012_0089),
    ("FW", 0x0012_0116),
    ("FX", 0x0012_00A0),
    ("KA", 0x000F_003F),
    ("KR", 0x0002_0019),
    ("KW", 0x0002_0006),
];

/// Mandatory label policies (an ML entry's mask).
const LABEL_LETTERS: &[(&str, u32)] = &[("NW", 0x1), ("NR", 0x2), ("NX", 0x4)];

/// An SDDL access mask: hexadecimal, or two-letter rights.
fn sddl_rights(text: &str) -> Option<u32> {
    if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        return u32::from_str_radix(hex, 16).ok();
    }
    if text.chars().all(|c| c.is_ascii_digit()) && !text.is_empty() {
        return text.parse().ok();
    }
    let mut mask = 0;
    for pair in text.as_bytes().chunks(2) {
        let pair = core::str::from_utf8(pair).ok()?;
        mask |= RIGHT_WORDS
            .iter()
            .chain(RIGHT_LETTERS)
            .chain(LABEL_LETTERS)
            .chain(&[("FX", 0x0012_00A0), ("KX", 0x0002_0019)])
            .find(|(name, _)| *name == pair)?
            .1;
    }
    Some(mask)
}

/// A mask as SDDL writes it: a whole mask's name, the letters of its
/// bits, or (a bit with no letters) hexadecimal. `label`: an ML entry's.
fn rights_sddl(mask: u32, label: bool) -> String {
    let letters: &[(&str, u32)] = if label { LABEL_LETTERS } else { RIGHT_LETTERS };
    if !label {
        if let Some((name, _)) = RIGHT_WORDS.iter().find(|(_, m)| *m == mask) {
            return name.to_string();
        }
    }
    let known: u32 = letters.iter().map(|(_, bit)| bit).sum();
    if mask == 0 || mask & !known != 0 {
        return format!("{mask:#x}");
    }
    letters.iter().filter(|(_, bit)| mask & bit != 0).map(|(name, _)| *name).collect()
}

/// ACE flags as SDDL writes them.
const ACE_FLAGS: &[(&str, u8)] = &[("OI", 0x01), ("CI", 0x02), ("NP", 0x04), ("IO", 0x08), ("ID", 0x10)];

/// An ACL in SDDL (`PAI(A;OICI;FA;;;BA)(D;;FW;;;WD)`, `(ML;;NW;;;LW)`):
/// its ACL and the control bits its flags give (P, AI, AR: SE_DACL_* for
/// a DACL, SE_SACL_* for a SACL). Allowing, denying and mandatory label
/// entries are kept; others (audit) left out.
fn sddl_acl(text: &str, sacl: bool) -> Option<(Vec<u8>, u16)> {
    let start = text.find('(').unwrap_or(text.len());
    let shift = if sacl { 1 } else { 0 };
    let mut control = 0;
    let mut flags_text = &text[..start];
    while !flags_text.is_empty() {
        let (bit, rest) = if let Some(rest) = flags_text.strip_prefix("AI") {
            (SE_DACL_AUTO_INHERITED, rest)
        } else if let Some(rest) = flags_text.strip_prefix("AR") {
            (SE_DACL_AUTO_INHERIT_REQ, rest)
        } else if let Some(rest) = flags_text.strip_prefix('P') {
            (SE_DACL_PROTECTED, rest)
        } else {
            return None;
        };
        control |= bit << shift;
        flags_text = rest;
    }
    let mut aces = Vec::new();
    for entry in text[start..].split(')').filter(|e| !e.is_empty()) {
        let fields: Vec<&str> = entry.strip_prefix('(')?.split(';').collect();
        if fields.len() < 6 {
            return None;
        }
        let kind = match fields[0] {
            "A" => super::acl::ACCESS_ALLOWED,
            "D" => super::acl::ACCESS_DENIED,
            "ML" => super::object_acl::MANDATORY_LABEL,
            // Audit and other entries: left out.
            _ => continue,
        };
        let mut flags = 0u8;
        for pair in fields[1].as_bytes().chunks(2) {
            flags |= ACE_FLAGS.iter().find(|(name, _)| name.as_bytes() == pair)?.1;
        }
        let (mask, sid) = (sddl_rights(fields[2])?, sddl_sid(fields[5])?);
        aces.push(if kind == super::object_acl::MANDATORY_LABEL {
            super::acl::Ace { kind, flags, mask: 0, sid: None, body: [mask.to_le_bytes().as_slice(), &sid.to_bytes()].concat() }
        } else {
            super::acl::Ace::new(kind, flags, mask, sid)
        });
    }
    Some((super::acl::build(&aces), control))
}

/// A DACL in SDDL (`PAI(A;OICI;FA;;;SY)…`): its entries and the control
/// bits its flags give. None if it does not parse.
pub fn dacl_from_sddl(text: &str) -> Option<(Vec<super::acl::Ace>, u16)> {
    let (acl, control) = sddl_acl(text, false)?;
    Some((super::acl::parse(&acl).ok()?, control))
}

/// An ACL's entries as SDDL writes them, after its control flags.
fn acl_sddl(acl: &[u8], control: u16, sacl: bool) -> String {
    let shift = if sacl { 1 } else { 0 };
    let mut out = String::new();
    if control & (SE_DACL_PROTECTED << shift) != 0 {
        out.push('P');
    }
    if control & (SE_DACL_AUTO_INHERIT_REQ << shift) != 0 {
        out.push_str("AR");
    }
    if control & (SE_DACL_AUTO_INHERITED << shift) != 0 {
        out.push_str("AI");
    }
    for ace in super::acl::parse(acl).unwrap_or_default() {
        let flags: String = ACE_FLAGS.iter().filter(|(_, bit)| ace.flags & bit != 0).map(|(name, _)| *name).collect();
        let (kind, mask, sid) = match ace.kind {
            super::acl::ACCESS_ALLOWED | super::acl::ACCESS_DENIED => {
                let Some(sid) = &ace.sid else { continue };
                (if ace.kind == super::acl::ACCESS_ALLOWED { "A" } else { "D" }, rights_sddl(ace.mask, false), sid.clone())
            }
            super::object_acl::MANDATORY_LABEL if ace.body.len() >= 12 => {
                let Some(sid) = Sid::from_bytes(&ace.body[4..]) else { continue };
                ("ML", rights_sddl(u32::from_le_bytes(ace.body[..4].try_into().expect("four bytes")), true), sid)
            }
            _ => continue,
        };
        out.push_str(&format!("({kind};{flags};{mask};;;{})", sid_sddl(&sid)));
    }
    out
}

/// A self-relative descriptor from a security descriptor string (SDDL):
/// `O:` owner, `G:` group, `D:` DACL (`D:NO_ACCESS_CONTROL` for a NULL
/// one) and `S:` SACL (its mandatory label), with their flags (`P`,
/// `AI`). None if it does not parse.
pub fn from_sddl(text: &str) -> Option<Vec<u8>> {
    let (mut owner, mut group, mut dacl, mut sacl) = (None, None, None, None);
    let mut control = 0;
    let mut rest = text.trim();
    while !rest.is_empty() {
        let (tag, body) = rest.split_at_checked(2)?;
        // The part runs to the next "X:" outside parentheses.
        let mut depth = 0;
        let mut end = body.len();
        for (i, c) in body.char_indices() {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                ':' if depth == 0 && i >= 1 && matches!(&body[i - 1..i], "O" | "G" | "D" | "S") => {
                    end = i - 1;
                    break;
                }
                _ => {}
            }
        }
        let part = &body[..end];
        match tag {
            "O:" => owner = Some(sddl_sid(part)?),
            "G:" => group = Some(sddl_sid(part)?),
            "D:" => {
                dacl = Some(if let Some(flags) = part.strip_suffix("NO_ACCESS_CONTROL") {
                    control |= sddl_acl(flags, false)?.1;
                    Vec::new()
                } else {
                    let (acl, flags) = sddl_acl(part, false)?;
                    control |= flags;
                    acl
                })
            }
            "S:" => {
                let (acl, flags) = sddl_acl(part, true)?;
                control |= flags;
                sacl = Some(acl);
            }
            _ => return None,
        }
        rest = &body[end..];
    }
    Some(build(owner.as_ref(), group.as_ref(), sacl.as_deref(), dacl.as_deref(), control))
}

/// A self-relative descriptor's parts as SDDL, those `information` asks
/// for (OWNER, GROUP, DACL, LABEL or SACL _SECURITY_INFORMATION), as
/// ConvertSecurityDescriptorToStringSecurityDescriptor writes them: `O:BA
/// G:…D:PAI(A;OICI;FA;;;SY)…S:AI(ML;;NW;;;LW)`. None if it is not one.
pub fn to_sddl(bytes: &[u8], information: u32) -> Option<String> {
    let p = parts(bytes, 0, false)?;
    if p.control & SE_SELF_RELATIVE == 0 {
        return None;
    }
    let at = |offset: u64| bytes.get(offset as usize..).filter(|_| offset != 0);
    let acl_at = |offset: u64| {
        let head = at(offset)?;
        let size = u16::from_le_bytes([*head.get(2)?, *head.get(3)?]) as usize;
        head.get(..size).map(<[u8]>::to_vec)
    };
    let mut out = String::new();
    if information & OWNER_SECURITY_INFORMATION != 0 {
        if let Some(owner) = at(p.owner).and_then(Sid::from_bytes) {
            out.push_str(&format!("O:{}", sid_sddl(&owner)));
        }
    }
    if information & GROUP_SECURITY_INFORMATION != 0 {
        if let Some(group) = at(p.group).and_then(Sid::from_bytes) {
            out.push_str(&format!("G:{}", sid_sddl(&group)));
        }
    }
    if information & DACL_SECURITY_INFORMATION != 0 && p.control & SE_DACL_PRESENT != 0 {
        out.push_str("D:");
        match acl_at(p.dacl) {
            Some(acl) => out.push_str(&acl_sddl(&acl, p.control, false)),
            None => {
                out.push_str(&acl_sddl(&[], p.control & (SE_DACL_PROTECTED | SE_DACL_AUTO_INHERITED), false));
                out.push_str("NO_ACCESS_CONTROL");
            }
        }
    }
    if information & (LABEL_SECURITY_INFORMATION | SACL_SECURITY_INFORMATION) != 0 && p.control & SE_SACL_PRESENT != 0 {
        if let Some(acl) = acl_at(p.sacl) {
            let text = acl_sddl(&acl, p.control, true);
            if !text.is_empty() {
                out.push_str("S:");
                out.push_str(&text);
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn sddl_strings_become_descriptors() {
        let bytes = from_sddl("O:BAG:SYD:PAI(A;;FA;;;BA)(A;OICIIO;GA;;;SY)(A;;0x1200a9;;;BU)").unwrap();
        let p = parts(&bytes, 0, false).unwrap();
        assert_eq!(p.control & SE_DACL_PRESENT, SE_DACL_PRESENT);
        assert_eq!(Sid::from_bytes(&bytes[p.owner as usize..]).unwrap(), Sid::parse("S-1-5-32-544").unwrap());
        assert_eq!(Sid::from_bytes(&bytes[p.group as usize..]).unwrap(), Sid::parse("S-1-5-18").unwrap());
        let aces = crate::win32::security::acl::parse(&bytes[p.dacl as usize..]).unwrap();
        assert_eq!(aces.len(), 3);
        assert_eq!((aces[0].mask, aces[1].flags, aces[1].mask, aces[2].mask), (0x001F_01FF, 0x0B, 0x1000_0000, 0x1200a9));
        assert_eq!(aces[2].sid, Sid::parse("S-1-5-32-545"));
        // A NULL DACL, and no DACL at all.
        let null = from_sddl("D:NO_ACCESS_CONTROL").unwrap();
        assert_eq!(parts(&null, 0, false).unwrap().dacl, 0);
        assert!(from_sddl("D:(A;;FA;;;S-1-5-21-1-2-3-1000)").is_some());
        assert!(from_sddl("D:(X;;FA").is_none());
        assert!(from_sddl("Q:BA").is_none());
    }

    /// CPython's `os.mkdir(path, 0o700)` (every `tempfile.mkdtemp`) asks
    /// for this descriptor; OWNER RIGHTS (`OW`) was not known and the
    /// conversion failed with ERROR_INVALID_ACL (#1913).
    #[test]
    fn cpythons_private_folder_descriptor_parses() {
        let text = "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FA;;;OW)";
        let bytes = from_sddl(text).unwrap();
        let p = parts(&bytes, 0, false).unwrap();
        assert_eq!(p.control & (SE_DACL_PRESENT | SE_DACL_PROTECTED), SE_DACL_PRESENT | SE_DACL_PROTECTED);
        let aces = crate::win32::security::acl::parse(&bytes[p.dacl as usize..]).unwrap();
        assert_eq!(aces[2].sid, Sid::parse("S-1-3-4"));
        assert_eq!(to_sddl(&bytes, DACL_SECURITY_INFORMATION).as_deref(), Some(text));
    }

    /// Every two-letter alias ConvertStringSidToSidW took on Windows Server
    /// 2025 (`scripts/windows-oracle/sddl1913.c`), each to its SID; the
    /// machine's own accounts' (S-1-5-21-*) aside. No other pair is one.
    #[test]
    fn sddl_aliases_name_the_sids_windows_gives_them() {
        let measured = include_str!("testdata/sddl1913-windows.txt");
        let mut known = 0;
        for line in measured.lines().filter(|l| !l.starts_with("sddl ")) {
            let (alias, sid) = line.split_once(" -> ").unwrap();
            if sid.ends_with('*') {
                continue;
            }
            assert_eq!(sddl_sid(alias).map(|s| s.to_string()).as_deref(), Some(sid), "{alias}");
            known += 1;
        }
        assert_eq!(known, SID_ALIASES.len());
        assert!(from_sddl("D:(A;;FA;;;QQ)").is_none());
    }

    #[test]
    fn sddl_is_written_as_windows_writes_it_and_read_back() {
        // #452: ConvertSecurityDescriptorToStringSecurityDescriptor's
        // spelling, as the windows-latest runner printed descriptors
        // (testdata/namedsec-appcontainer-objects-windows.txt): whole
        // masks by name, others by their bits' letters lowest first, hex
        // when a bit has none; flags P and AI; the SACL's label.
        for text in [
            "O:BAG:SYD:PAI(A;OICI;FA;;;SY)(A;OICIIO;GXGR;;;BU)(A;;0x1200a9;;;S-1-15-2-2)(D;ID;FW;;;WD)",
            "D:P(A;;CCDCLCSWRPSDRCWDWO;;;BA)(A;;CCRC;;;AC)S:AI(ML;;NWNR;;;ME)",
            "D:(A;CI;KA;;;WD)(A;CI;KR;;;RC)(D;;KW;;;AN)",
            "D:NO_ACCESS_CONTROLS:AI(ML;OICIID;NW;;;LW)",
            "D:PNO_ACCESS_CONTROL",
            "O:S-1-5-21-1-2-3-1000D:AI(A;OICIIOID;SDGXGWGR;;;AU)",
        ] {
            let bytes = from_sddl(text).unwrap_or_else(|| panic!("{text}"));
            assert_eq!(to_sddl(&bytes, 0x1F).as_deref(), Some(text));
        }
        // Only what is asked for; KX reads as KR, generic letters as bits.
        let bytes = from_sddl("O:BAD:(A;;KX;;;BU)(A;;GAGR;;;SY)S:(ML;;NW;;;HI)").unwrap();
        assert_eq!(to_sddl(&bytes, DACL_SECURITY_INFORMATION).as_deref(), Some("D:(A;;KR;;;BU)(A;;GAGR;;;SY)"));
        assert_eq!(to_sddl(&bytes, LABEL_SECURITY_INFORMATION).as_deref(), Some("S:(ML;;NW;;;HI)"));
        assert_eq!(to_sddl(&bytes, OWNER_SECURITY_INFORMATION).as_deref(), Some("O:BA"));
        let p = parts(&bytes, 0, false).unwrap();
        assert_eq!(p.control & (SE_DACL_PRESENT | SE_SACL_PRESENT), SE_DACL_PRESENT | SE_SACL_PRESENT);
        assert!(from_sddl("D:Q(A;;FA;;;BA)").is_none());
        assert_eq!(to_sddl(&[1, 0, 0, 0], 4), None, "not self-relative");
    }

    #[test]
    fn self_relative_descriptors_hold_their_parts_at_offsets() {
        let owner = Sid::parse("S-1-5-21-1-2-3-1000").unwrap();
        let group = Sid::parse("S-1-5-21-1-2-3-513").unwrap();
        let bytes = self_relative(Some(&owner), Some(&group), Some(&[]));
        let p = parts(&bytes, 0x5000, false).unwrap();
        assert_eq!(p.control, SE_SELF_RELATIVE | SE_DACL_PRESENT);
        assert_eq!(p.owner, 0x5000 + 20);
        assert_eq!(p.group, 0x5000 + 20 + owner.to_bytes().len() as u64);
        // A NULL DACL: present, but no list.
        assert_eq!((p.dacl, p.sacl), (0, 0));
        assert_eq!(Sid::from_bytes(&bytes[20..]).unwrap(), owner);
        let size = |_: u64| owner.to_bytes().len() as u32;
        assert_eq!(length(&p, size, |_| Vec::new()) as usize, bytes.len());
        // The pointer size does not matter to a self-relative one.
        assert_eq!(parts(&bytes, 0x5000, true), Some(p));
        // Only what was asked for.
        let dacl_only = self_relative(None, None, Some(&[]));
        assert_eq!(dacl_only, [1, 0, 0x04, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(parts(&dacl_only, 0x5000, false).unwrap().owner, 0);
    }

    #[test]
    fn absolute_descriptors_hold_pointers_for_the_process() {
        // InitializeSecurityDescriptor, then SetSecurityDescriptorOwner.
        let mut x86 = vec![1u8, 0, 0x01, 0x00];
        x86.extend_from_slice(&0x0040_1000u32.to_le_bytes());
        x86.extend_from_slice(&[0; 8]);
        x86.extend_from_slice(&0x0040_2000u32.to_le_bytes());
        let p = parts(&x86, 0x9000, false).unwrap();
        assert_eq!((p.control, p.owner, p.group, p.dacl), (SE_OWNER_DEFAULTED, 0x0040_1000, 0, 0x0040_2000));
        let mut x64 = vec![1u8, 0, 0x04, 0x00, 0, 0, 0, 0];
        x64.extend_from_slice(&0x1_4000_1000u64.to_le_bytes());
        x64.extend_from_slice(&0x1_4000_2000u64.to_le_bytes());
        x64.extend_from_slice(&[0; 8]);
        x64.extend_from_slice(&0x1_4000_3000u64.to_le_bytes());
        let p = parts(&x64, 0x9000, true).unwrap();
        assert_eq!((p.owner, p.group, p.sacl, p.dacl), (0x1_4000_1000, 0x1_4000_2000, 0, 0x1_4000_3000));
        // Not a descriptor, or cut short.
        assert_eq!(parts(&[2, 0, 0, 0], 0, false), None);
        assert_eq!(parts(&x64[..20], 0, true), None);
    }
}
