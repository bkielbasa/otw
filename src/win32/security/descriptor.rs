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
pub const SE_SELF_RELATIVE: u16 = 0x8000;

/// SECURITY_INFORMATION bits.
pub const OWNER_SECURITY_INFORMATION: u32 = 0x1;
pub const GROUP_SECURITY_INFORMATION: u32 = 0x2;
pub const DACL_SECURITY_INFORMATION: u32 = 0x4;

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
    let mut control = SE_SELF_RELATIVE;
    let mut bytes = vec![1u8, 0, 0, 0];
    bytes.extend_from_slice(&[0u8; 16]);
    let put = |bytes: &mut Vec<u8>, field: usize, part: &[u8]| {
        let offset = bytes.len() as u32;
        bytes[field..field + 4].copy_from_slice(&offset.to_le_bytes());
        bytes.extend_from_slice(part);
    };
    if let Some(owner) = owner {
        put(&mut bytes, 4, &owner.to_bytes());
    }
    if let Some(group) = group {
        put(&mut bytes, 8, &group.to_bytes());
    }
    if let Some(dacl) = dacl {
        control |= SE_DACL_PRESENT;
        if !dacl.is_empty() {
            put(&mut bytes, 16, dacl);
        }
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

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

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
