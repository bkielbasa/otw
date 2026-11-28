//! Access control lists as programs build them: SetEntriesInAcl merging
//! explicit entries into an existing list, in Windows' canonical order
//! (explicit denials, explicit grants, then inherited entries).
//!
//! ```text
//! ACL:  revision u8, sbz u8, size u16, count u16, sbz u16, then the ACEs
//! ACE:  type u8, flags u8, size u16, then for allowed (0) and denied (1)
//!       entries: mask u32 and the SID
//! ```

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::sid::Sid;

pub const ACL_REVISION: u8 = 2;
pub const ACCESS_ALLOWED: u8 = 0;
pub const ACCESS_DENIED: u8 = 1;
/// The ACE came from the parent (INHERITED_ACE).
pub const INHERITED: u8 = 0x10;

/// ACCESS_MODE values of EXPLICIT_ACCESS.
pub const NOT_USED_ACCESS: u32 = 0;
pub const GRANT_ACCESS: u32 = 1;
pub const SET_ACCESS: u32 = 2;
pub const DENY_ACCESS: u32 = 3;
pub const REVOKE_ACCESS: u32 = 4;

const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INVALID_ACL: u32 = 1336;

/// An ACE: its type, flags and, for access-allowed and access-denied
/// entries, the mask and trustee. Other kinds keep their bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ace {
    pub kind: u8,
    pub flags: u8,
    pub mask: u32,
    pub sid: Option<Sid>,
    /// The ACE's bytes after its header, for kinds OTW does not read.
    pub body: Vec<u8>,
}

impl Ace {
    pub fn new(kind: u8, flags: u8, mask: u32, sid: Sid) -> Self {
        Self { kind, flags, mask, sid: Some(sid), body: Vec::new() }
    }

    fn bytes(&self) -> Vec<u8> {
        let body = match &self.sid {
            Some(sid) if self.kind <= ACCESS_DENIED => [self.mask.to_le_bytes().as_slice(), &sid.to_bytes()].concat(),
            _ => self.body.clone(),
        };
        let mut bytes = vec![self.kind, self.flags];
        bytes.extend_from_slice(&((body.len() + 4) as u16).to_le_bytes());
        bytes.extend_from_slice(&body);
        bytes
    }

    fn inherited(&self) -> bool {
        self.flags & INHERITED != 0
    }
}

/// The ACEs of an ACL.
pub fn parse(acl: &[u8]) -> Result<Vec<Ace>, u32> {
    if acl.len() < 8 || !(2..=4).contains(&acl[0]) {
        return Err(ERROR_INVALID_ACL);
    }
    let size = (u16::from_le_bytes([acl[2], acl[3]]) as usize).min(acl.len());
    let count = u16::from_le_bytes([acl[4], acl[5]]) as usize;
    let mut aces = Vec::with_capacity(count);
    let mut at = 8;
    for _ in 0..count {
        let header = acl.get(at..at + 4).ok_or(ERROR_INVALID_ACL)?;
        let length = u16::from_le_bytes([header[2], header[3]]) as usize;
        if length < 4 || at + length > size {
            return Err(ERROR_INVALID_ACL);
        }
        let body = &acl[at + 4..at + length];
        let (kind, flags) = (header[0], header[1]);
        let ace = if kind <= ACCESS_DENIED && body.len() >= 12 {
            let mask = u32::from_le_bytes(body[..4].try_into().expect("four bytes"));
            Ace { kind, flags, mask, sid: Some(Sid::from_bytes(&body[4..]).ok_or(ERROR_INVALID_ACL)?), body: Vec::new() }
        } else {
            Ace { kind, flags, mask: 0, sid: None, body: body.to_vec() }
        };
        aces.push(ace);
        at += length;
    }
    Ok(aces)
}

/// An ACL holding `aces`.
pub fn build(aces: &[Ace]) -> Vec<u8> {
    let body: Vec<u8> = aces.iter().flat_map(Ace::bytes).collect();
    let mut acl = vec![ACL_REVISION, 0];
    acl.extend_from_slice(&((body.len() + 8) as u16).to_le_bytes());
    acl.extend_from_slice(&(aces.len() as u16).to_le_bytes());
    acl.extend_from_slice(&[0, 0]);
    acl.extend_from_slice(&body);
    acl
}

/// One EXPLICIT_ACCESS: permissions, mode, inheritance, trustee.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub permissions: u32,
    pub mode: u32,
    pub inheritance: u32,
    pub trustee: Sid,
}

/// SetEntriesInAcl: `old` with `entries` applied, in canonical order.
pub fn set_entries(old: &[Ace], entries: &[Entry]) -> Result<Vec<Ace>, u32> {
    let mut explicit: Vec<Ace> = old.iter().filter(|a| !a.inherited()).cloned().collect();
    let inherited: Vec<Ace> = old.iter().filter(|a| a.inherited()).cloned().collect();
    let of = |ace: &Ace, trustee: &Sid| ace.kind <= ACCESS_DENIED && ace.sid.as_ref() == Some(trustee);
    for entry in entries {
        // grfInheritance: the ACE flags OBJECT_INHERIT, CONTAINER_INHERIT,
        // NO_PROPAGATE_INHERIT and INHERIT_ONLY.
        let flags = (entry.inheritance & 0x0F) as u8;
        let add = |explicit: &mut Vec<Ace>, kind: u8| {
            match explicit.iter_mut().find(|a| a.kind == kind && a.flags == flags && of(a, &entry.trustee)) {
                Some(existing) => existing.mask |= entry.permissions,
                None => explicit.push(Ace::new(kind, flags, entry.permissions, entry.trustee.clone())),
            }
        };
        match entry.mode {
            NOT_USED_ACCESS => {}
            GRANT_ACCESS => add(&mut explicit, ACCESS_ALLOWED),
            SET_ACCESS => {
                explicit.retain(|a| !of(a, &entry.trustee));
                add(&mut explicit, ACCESS_ALLOWED);
            }
            DENY_ACCESS => add(&mut explicit, ACCESS_DENIED),
            REVOKE_ACCESS => explicit.retain(|a| !of(a, &entry.trustee)),
            // Audit modes belong to system ACLs.
            _ => return Err(ERROR_INVALID_PARAMETER),
        }
    }
    let mut out: Vec<Ace> = explicit.iter().filter(|a| a.kind == ACCESS_DENIED).cloned().collect();
    out.extend(explicit.into_iter().filter(|a| a.kind != ACCESS_DENIED));
    out.extend(inherited);
    Ok(out)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn sid(text: &str) -> Sid {
        Sid::parse(text).unwrap()
    }

    #[test]
    fn acls_round_trip() {
        let aces = vec![Ace::new(ACCESS_DENIED, 0, 0x1, sid("S-1-1-0")), Ace::new(ACCESS_ALLOWED, 3, 0x1F01FF, sid("S-1-5-18"))];
        let bytes = build(&aces);
        assert_eq!(bytes[0], 2);
        assert_eq!(u16::from_le_bytes([bytes[2], bytes[3]]) as usize, bytes.len());
        assert_eq!(bytes[4], 2);
        // Each ACE: 4 header + 4 mask + the SID.
        assert_eq!(bytes.len(), 8 + (8 + 12) + (8 + 12));
        assert_eq!(parse(&bytes).unwrap(), aces);
        assert_eq!(parse(&[9, 0, 8, 0, 0, 0, 0, 0]), Err(ERROR_INVALID_ACL));
    }

    #[test]
    fn grants_merge_and_denials_come_first() {
        let user = sid("S-1-5-21-1-2-3-1000");
        let entries = [
            Entry { permissions: 0x1, mode: GRANT_ACCESS, inheritance: 0, trustee: user.clone() },
            Entry { permissions: 0x2, mode: GRANT_ACCESS, inheritance: 0, trustee: user.clone() },
            Entry { permissions: 0x4, mode: DENY_ACCESS, inheritance: 0, trustee: sid("S-1-1-0") },
        ];
        let out = set_entries(&[], &entries).unwrap();
        assert_eq!(out.len(), 2);
        assert_eq!((out[0].kind, out[0].mask), (ACCESS_DENIED, 0x4));
        assert_eq!((out[1].kind, out[1].mask), (ACCESS_ALLOWED, 0x3));
    }

    #[test]
    fn set_and_revoke_replace_a_trustees_entries() {
        let user = sid("S-1-5-21-1-2-3-1000");
        let old = vec![
            Ace::new(ACCESS_DENIED, 0, 0x8, user.clone()),
            Ace::new(ACCESS_ALLOWED, 0, 0x1, user.clone()),
            Ace::new(ACCESS_ALLOWED, INHERITED, 0x10, sid("S-1-5-18")),
        ];
        let set = [Entry { permissions: 0x20, mode: SET_ACCESS, inheritance: 2, trustee: user.clone() }];
        let out = set_entries(&old, &set).unwrap();
        assert_eq!(out.len(), 2);
        assert_eq!((out[0].kind, out[0].flags, out[0].mask), (ACCESS_ALLOWED, 2, 0x20));
        assert!(out[1].flags & INHERITED != 0, "inherited entries stay last");
        let revoke = [Entry { permissions: 0, mode: REVOKE_ACCESS, inheritance: 0, trustee: user }];
        assert_eq!(set_entries(&old, &revoke).unwrap().len(), 1);
        let audit = [Entry { permissions: 1, mode: 5, inheritance: 0, trustee: sid("S-1-1-0") }];
        assert_eq!(set_entries(&old, &audit), Err(ERROR_INVALID_PARAMETER));
    }
}
