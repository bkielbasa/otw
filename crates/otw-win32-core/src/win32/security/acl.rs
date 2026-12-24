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

/// Where each ACE of an ACL lies in it (offset, length), and the bytes
/// its header and ACEs use.
pub fn spans(acl: &[u8]) -> Result<(Vec<(usize, usize)>, usize), u32> {
    if acl.len() < 8 || !(2..=4).contains(&acl[0]) {
        return Err(ERROR_INVALID_ACL);
    }
    let size = (u16::from_le_bytes([acl[2], acl[3]]) as usize).min(acl.len());
    let count = u16::from_le_bytes([acl[4], acl[5]]) as usize;
    let mut spans = Vec::with_capacity(count);
    let mut at = 8;
    for _ in 0..count {
        let header = acl.get(at..at + 4).ok_or(ERROR_INVALID_ACL)?;
        let length = u16::from_le_bytes([header[2], header[3]]) as usize;
        if length < 4 || at + length > size {
            return Err(ERROR_INVALID_ACL);
        }
        spans.push((at, length));
        at += length;
    }
    Ok((spans, at))
}

/// `DeleteAce`: the ACL without its ACE `index`, the ACEs after it moved
/// up (the ACL's size stays; the room is free at its end).
pub fn delete_ace(acl: &mut [u8], index: usize) -> Result<(), u32> {
    let (spans, used) = spans(acl)?;
    let &(at, length) = spans.get(index).ok_or(87u32)?; // ERROR_INVALID_PARAMETER
    acl.copy_within(at + length..used, at);
    acl[used - length..used].fill(0);
    let count = (spans.len() - 1) as u16;
    acl[4..6].copy_from_slice(&count.to_le_bytes());
    Ok(())
}

/// `AddAce`: `aces` (whole ACEs, one after another) put in before ACE
/// `index` (at the end for an index past the last, `MAXDWORD`).
pub fn add_aces(acl: &mut [u8], index: u32, aces: &[u8]) -> Result<(), u32> {
    let (spans, used) = spans(acl)?;
    let size = (u16::from_le_bytes([acl[2], acl[3]]) as usize).min(acl.len());
    // The list: whole ACEs filling it exactly.
    let mut added = 0u16;
    let mut at = 0;
    while at < aces.len() {
        let length = aces.get(at + 2..at + 4).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]) as usize);
        if length < 4 || at + length > aces.len() {
            return Err(87); // ERROR_INVALID_PARAMETER
        }
        at += length;
        added += 1;
    }
    if used + aces.len() > size {
        return Err(1344); // ERROR_ALLOTTED_SPACE_EXCEEDED
    }
    let at = spans.get(index as usize).map_or(used, |&(at, _)| at);
    acl.copy_within(at..used, at + aces.len());
    acl[at..at + aces.len()].copy_from_slice(aces);
    let count = spans.len() as u16 + added;
    acl[4..6].copy_from_slice(&count.to_le_bytes());
    Ok(())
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
/// The new ACEs come before the old explicit ones, in the entries' order;
/// an entry for a trustee an ACE of the same kind and flags has already
/// adds its rights to that one (`api1884.c` `r2-seia merge`, `grant-same`).
pub fn set_entries(old: &[Ace], entries: &[Entry]) -> Result<Vec<Ace>, u32> {
    let mut kept: Vec<Ace> = old.iter().filter(|a| !a.inherited()).cloned().collect();
    let mut fresh: Vec<Ace> = Vec::new();
    let inherited: Vec<Ace> = old.iter().filter(|a| a.inherited()).cloned().collect();
    let of = |ace: &Ace, trustee: &Sid| ace.kind <= ACCESS_DENIED && ace.sid.as_ref() == Some(trustee);
    for entry in entries {
        // grfInheritance: the ACE flags OBJECT_INHERIT, CONTAINER_INHERIT,
        // NO_PROPAGATE_INHERIT and INHERIT_ONLY.
        let flags = (entry.inheritance & 0x0F) as u8;
        let add = |fresh: &mut Vec<Ace>, kept: &mut Vec<Ace>, kind: u8| {
            match fresh.iter_mut().chain(kept.iter_mut()).find(|a| a.kind == kind && a.flags == flags && of(a, &entry.trustee)) {
                Some(existing) => existing.mask |= entry.permissions,
                None => fresh.push(Ace::new(kind, flags, entry.permissions, entry.trustee.clone())),
            }
        };
        match entry.mode {
            NOT_USED_ACCESS => {}
            GRANT_ACCESS => add(&mut fresh, &mut kept, ACCESS_ALLOWED),
            SET_ACCESS => {
                kept.retain(|a| !of(a, &entry.trustee));
                fresh.retain(|a| !of(a, &entry.trustee));
                add(&mut fresh, &mut kept, ACCESS_ALLOWED);
            }
            DENY_ACCESS => add(&mut fresh, &mut kept, ACCESS_DENIED),
            REVOKE_ACCESS => {
                kept.retain(|a| !of(a, &entry.trustee));
                fresh.retain(|a| !of(a, &entry.trustee));
            }
            // Audit modes belong to system ACLs.
            _ => return Err(ERROR_INVALID_PARAMETER),
        }
    }
    let explicit: Vec<Ace> = fresh.into_iter().chain(kept).collect();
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

    #[test]
    fn aces_are_deleted_and_added_in_place() {
        // What the .NET Framework's shim does to a descriptor's DACL: one
        // ACE out, others in, the ACL's size kept.
        let everyone = Sid::from_bytes(&[1, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0]).unwrap();
        let system = Sid::from_bytes(&[1, 1, 0, 0, 0, 0, 0, 5, 18, 0, 0, 0]).unwrap();
        let first = Ace::new(0, 0, 1, everyone.clone());
        let second = Ace::new(0, 0, 2, system.clone());
        let mut acl = build(&[first.clone(), second.clone()]);
        let size = acl.len();
        acl.resize(size + 40, 0);
        acl[2..4].copy_from_slice(&((size + 40) as u16).to_le_bytes());
        delete_ace(&mut acl, 0).unwrap();
        let (spans, used) = spans(&acl).unwrap();
        assert_eq!(spans.len(), 1);
        assert_eq!(used, 8 + second.bytes().len());
        assert_eq!(parse(&acl).unwrap()[0].mask, 2);
        assert_eq!(delete_ace(&mut acl, 5), Err(87));
        // Back in, before the other; then one at the end.
        add_aces(&mut acl, 0, &first.bytes()).unwrap();
        add_aces(&mut acl, u32::MAX, &Ace::new(1, 0, 3, everyone).bytes()).unwrap();
        let masks: Vec<u32> = parse(&acl).unwrap().iter().map(|ace| ace.mask).collect();
        assert_eq!(masks, vec![1, 2, 3]);
        assert_eq!(add_aces(&mut acl, 0, &[0, 0, 200, 0]), Err(87), "not a whole ACE");
        let big = Ace::new(0, 0, 4, system).bytes().repeat(4);
        assert_eq!(add_aces(&mut acl, 0, &big), Err(1344), "no room");
    }
}
