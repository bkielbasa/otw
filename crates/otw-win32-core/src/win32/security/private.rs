//! Private object security: the descriptors a program keeps for objects
//! of its own (CreatePrivateObjectSecurity and its kin in ADVAPI32, the
//! Rtl*SecurityObject functions under them), worked out as Windows does.
//!
//! A new object's descriptor comes from its parent's and the one its
//! creator asks for:
//!
//! - **Owner**: the creator's (checked against the token unless
//!   SEF_AVOID_OWNER_CHECK), else the parent's with
//!   SEF_DEFAULT_OWNER_FROM_PARENT, else the token's default owner.
//!   **Group** likewise (SEF_DEFAULT_GROUP_FROM_PARENT, the token's
//!   primary group).
//! - **DACL**: a creator's DACL that is not defaulted is used. With
//!   SEF_DACL_AUTO_INHERIT (and not SE_DACL_PROTECTED) its own entries
//!   are kept, its entries marked INHERITED dropped, and what the parent
//!   hands down follows them (SE_DACL_AUTO_INHERITED). Without one, what
//!   the parent hands down; nothing handed down: a defaulted creator
//!   DACL, else the token's default DACL.
//! - **SACL** the same way (SEF_SACL_AUTO_INHERIT), with no token
//!   default; one from the creator with audit entries needs
//!   SeSecurityPrivilege (ERROR_PRIVILEGE_NOT_HELD) unless
//!   SEF_AVOID_PRIVILEGE_CHECK. SEF_MACL_* replace the label with the
//!   token's integrity level and that policy.
//!
//! What a parent hands down, entry by entry (OBJECT_INHERIT for objects,
//! CONTAINER_INHERIT for containers; NO_PROPAGATE stops after one level;
//! an object entry with an inherited object type only applies to objects
//! of that type, and a container passes it on inherit-only):
//!
//! ```text
//! parent entry        container child                    object child
//! (A;OICI;FA;;;X)  -> (A;OICIID;FA;;;X)                   (A;ID;FA;;;X)
//! (A;OICIIO;GA;;;X)-> (A;ID;FA;;;X)(A;OICIIOID;GA;;;X)    (A;ID;FA;;;X)
//! (A;OICIIO;GA;;;CO)->(A;ID;FA;;;owner)(A;OICIIOID;GA;;;CO) (A;ID;FA;;;owner)
//! (A;OI;FR;;;X)    -> (A;OIIOID;FR;;;X)                   (A;ID;FR;;;X)
//! (A;CINP;FR;;;X)  -> (A;ID;FR;;;X)                       -
//! ```
//!
//! An entry that applies to the child with generic rights or CREATOR
//! OWNER / CREATOR GROUP and is also passed on is split: the child's own
//! (rights mapped, the owner or group put in) and an inherit-only copy as
//! it was. INHERITED (ID) marks entries only under auto-inheritance.
//!
//! Firefox (xul.dll's nsLocalFile::MoveTo) asks it after moving a file:
//! the parent's descriptor and the file's go in with
//! SEF_DACL_AUTO_INHERIT | SEF_AVOID_PRIVILEGE_CHECK |
//! SEF_AVOID_OWNER_CHECK; when the inherited entries that come out are
//! as many as the file has, it leaves the file's DACL alone, else it
//! resets it to inherit from its new folder.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::acl::{self, Ace};
use super::descriptor::{self, *};
use super::object_acl::Mapping;
use super::sid::{self, Sid};
use super::token::Token;

/// AutoInheritFlags.
pub const SEF_DACL_AUTO_INHERIT: u32 = 0x01;
pub const SEF_SACL_AUTO_INHERIT: u32 = 0x02;
pub const SEF_DEFAULT_DESCRIPTOR_FOR_OBJECT: u32 = 0x04;
pub const SEF_AVOID_PRIVILEGE_CHECK: u32 = 0x08;
pub const SEF_AVOID_OWNER_CHECK: u32 = 0x10;
pub const SEF_DEFAULT_OWNER_FROM_PARENT: u32 = 0x20;
pub const SEF_DEFAULT_GROUP_FROM_PARENT: u32 = 0x40;
pub const SEF_MACL_NO_WRITE_UP: u32 = 0x100;
pub const SEF_MACL_NO_READ_UP: u32 = 0x200;
pub const SEF_MACL_NO_EXECUTE_UP: u32 = 0x400;

/// SECURITY_INFORMATION's protection bits.
pub const PROTECTED_DACL: u32 = 0x8000_0000;
pub const PROTECTED_SACL: u32 = 0x4000_0000;

/// ACE flags.
const OBJECT_INHERIT: u8 = 0x01;
const CONTAINER_INHERIT: u8 = 0x02;
const NO_PROPAGATE_INHERIT: u8 = 0x04;
const INHERIT_ONLY: u8 = 0x08;
/// SUCCESSFUL_ACCESS_ACE_FLAG | FAILED_ACCESS_ACE_FLAG (audit entries).
const AUDIT_FLAGS: u8 = 0xC0;

const MANDATORY_LABEL: u8 = 0x11;
const GENERIC_ALL_BITS: u32 = 0xF000_0000;

/// Errors (Win32 codes).
pub const INVALID_OWNER: u32 = 1307;
pub const INVALID_PRIMARY_GROUP: u32 = 1308;
pub const PRIVILEGE_NOT_HELD: u32 = 1314;
pub const INVALID_ACL: u32 = 1336;
pub const INVALID_SECURITY_DESCR: u32 = 1338;
pub const INVALID_LABEL: u32 = 1347;

pub type Guid = [u8; 16];

/// An access list in a descriptor: absent, NULL (no list: all access),
/// or its entries.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum List {
    #[default]
    Absent,
    Null,
    Entries(Vec<Ace>),
}

impl List {
    fn present(&self) -> bool {
        !matches!(self, List::Absent)
    }

    fn entries(&self) -> Option<&[Ace]> {
        match self {
            List::Entries(aces) => Some(aces),
            _ => None,
        }
    }

    /// As [`descriptor::build`] takes it.
    fn bytes(&self) -> Option<Vec<u8>> {
        match self {
            List::Absent => None,
            List::Null => Some(Vec::new()),
            List::Entries(aces) => Some(acl_bytes(aces)),
        }
    }
}

/// A security descriptor taken apart.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Descriptor {
    /// SE_* bits other than SE_SELF_RELATIVE, SE_DACL_PRESENT and
    /// SE_SACL_PRESENT (those follow from the lists).
    pub control: u16,
    pub owner: Option<Sid>,
    pub group: Option<Sid>,
    pub dacl: List,
    pub sacl: List,
}

impl Descriptor {
    /// A self-relative descriptor's parts. None if it is not one.
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let parts = descriptor::parts(bytes, 0, false)?;
        if parts.control & SE_SELF_RELATIVE == 0 {
            return None;
        }
        let sid_at = |at: u64| if at == 0 { Some(None) } else { bytes.get(at as usize..).map(Sid::from_bytes) };
        let list_at = |present: u16, at: u64| -> Option<List> {
            if parts.control & present == 0 {
                return Some(List::Absent);
            }
            if at == 0 {
                return Some(List::Null);
            }
            let rest = bytes.get(at as usize..)?;
            acl::parse(rest).ok().map(List::Entries)
        };
        Some(Descriptor {
            control: parts.control & !(SE_SELF_RELATIVE | SE_DACL_PRESENT | SE_SACL_PRESENT),
            owner: sid_at(parts.owner)?,
            group: sid_at(parts.group)?,
            dacl: list_at(SE_DACL_PRESENT, parts.dacl)?,
            sacl: list_at(SE_SACL_PRESENT, parts.sacl)?,
        })
    }

    /// As a self-relative descriptor (SACL, DACL, owner, group).
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut control = self.control;
        if !self.dacl.present() {
            control &= !(SE_DACL_DEFAULTED | SE_DACL_PROTECTED | SE_DACL_AUTO_INHERITED | SE_DACL_AUTO_INHERIT_REQ);
        }
        if !self.sacl.present() {
            control &= !(SE_SACL_DEFAULTED | SE_SACL_PROTECTED | SE_SACL_AUTO_INHERITED | 0x0200);
        }
        descriptor::build(self.owner.as_ref(), self.group.as_ref(), self.sacl.bytes().as_deref(), self.dacl.bytes().as_deref(), control)
    }

    /// GetPrivateObjectSecurity: the parts `information` names
    /// (OWNER, GROUP, DACL, SACL, LABEL: the SACL's label entries alone),
    /// with their control bits.
    pub fn select(&self, information: u32) -> Descriptor {
        let mut out = Descriptor::default();
        if information & OWNER_SECURITY_INFORMATION != 0 {
            out.owner = self.owner.clone();
            out.control |= self.control & SE_OWNER_DEFAULTED;
        }
        if information & GROUP_SECURITY_INFORMATION != 0 {
            out.group = self.group.clone();
            out.control |= self.control & SE_GROUP_DEFAULTED;
        }
        if information & DACL_SECURITY_INFORMATION != 0 {
            out.dacl = self.dacl.clone();
            out.control |= self.control & (SE_DACL_DEFAULTED | SE_DACL_PROTECTED | SE_DACL_AUTO_INHERITED);
        }
        if information & SACL_SECURITY_INFORMATION != 0 {
            out.sacl = self.sacl.clone();
        } else if information & LABEL_SECURITY_INFORMATION != 0 {
            out.sacl = match &self.sacl {
                List::Entries(aces) => List::Entries(aces.iter().filter(|ace| ace.kind == MANDATORY_LABEL).cloned().collect()),
                other => other.clone(),
            };
        }
        if information & (SACL_SECURITY_INFORMATION | LABEL_SECURITY_INFORMATION) != 0 {
            out.control |= self.control & (SE_SACL_DEFAULTED | SE_SACL_PROTECTED | SE_SACL_AUTO_INHERITED);
        }
        out
    }
}

/// An ACL with `aces`: revision 4 (ACL_REVISION_DS) if any is an object
/// entry, else 2.
fn acl_bytes(aces: &[Ace]) -> Vec<u8> {
    let mut bytes = acl::build(aces);
    if aces.iter().any(|ace| is_object(ace.kind)) {
        bytes[0] = 4;
    }
    bytes
}

/// The object ACE kinds (allowed, denied, audit, alarm; callback ones):
/// mask, flags, object type, inherited object type, SID.
fn is_object(kind: u8) -> bool {
    matches!(kind, 5..=8 | 0x0B | 0x0C | 0x0F | 0x10)
}

/// An entry's mask (a label's: its policy).
pub fn mask_of(ace: &Ace) -> u32 {
    if ace.kind <= acl::ACCESS_DENIED && ace.sid.is_some() {
        return ace.mask;
    }
    ace.body.get(..4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn set_mask(ace: &mut Ace, mask: u32) {
    if ace.kind <= acl::ACCESS_DENIED && ace.sid.is_some() {
        ace.mask = mask;
    } else if ace.body.len() >= 4 {
        ace.body[..4].copy_from_slice(&mask.to_le_bytes());
    }
}

/// Object entries' ACE_OBJECT_TYPE_PRESENT / ACE_INHERITED_OBJECT_TYPE_PRESENT.
fn object_flags(ace: &Ace) -> u32 {
    ace.body.get(4..8).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn sid_offset(ace: &Ace) -> usize {
    if is_object(ace.kind) {
        let flags = object_flags(ace);
        8 + 16 * ((flags & 1) + ((flags >> 1) & 1)) as usize
    } else {
        4
    }
}

pub fn sid_of(ace: &Ace) -> Option<Sid> {
    if ace.kind <= acl::ACCESS_DENIED && ace.sid.is_some() {
        return ace.sid.clone();
    }
    ace.body.get(sid_offset(ace)..).and_then(Sid::from_bytes)
}

fn set_sid(ace: &mut Ace, new: &Sid) {
    if ace.kind <= acl::ACCESS_DENIED && ace.sid.is_some() {
        ace.sid = Some(new.clone());
        return;
    }
    let at = sid_offset(ace);
    let Some(old) = ace.body.get(at..).and_then(Sid::from_bytes) else {
        return;
    };
    let end = at + Sid::length(old.sub.len());
    let rest = ace.body[end..].to_vec();
    ace.body.truncate(at);
    ace.body.extend_from_slice(&new.to_bytes());
    ace.body.extend_from_slice(&rest);
}

/// An object entry's inherited object type, if it names one.
fn inherited_object_type(ace: &Ace) -> Option<Guid> {
    if !is_object(ace.kind) || object_flags(ace) & 2 == 0 {
        return None;
    }
    let at = 8 + if object_flags(ace) & 1 != 0 { 16 } else { 0 };
    ace.body.get(at..at + 16).map(|b| b.try_into().expect("sixteen bytes"))
}

/// Whether the entry's mask is an access mask generic rights map in (not
/// a label's policy or a claim's).
fn maps(ace: &Ace) -> bool {
    !(0x11..=0x14).contains(&ace.kind)
}

fn creator_owner() -> Sid {
    Sid::new(3, &[0])
}

fn creator_group() -> Sid {
    Sid::new(3, &[1])
}

/// The owner and group CREATOR OWNER and CREATOR GROUP stand for.
#[derive(Clone, Copy, Default)]
pub struct Creators<'a> {
    pub owner: Option<&'a Sid>,
    pub group: Option<&'a Sid>,
}

/// Whether the entry stands for the creator (CREATOR OWNER or GROUP).
fn names_creator(ace: &Ace) -> bool {
    sid_of(ace).is_some_and(|sid| sid == creator_owner() || sid == creator_group())
}

/// The entry as it applies to the object itself: rights mapped (with
/// `mapping`), CREATOR OWNER / GROUP made the owner / group. None when
/// it names a creator OTW was given no SID for.
fn effective(ace: &Ace, mapping: Option<Mapping>, creators: Creators) -> Option<Ace> {
    let mut out = ace.clone();
    if let (Some(mapping), true) = (mapping, maps(ace)) {
        set_mask(&mut out, mapping.map(mask_of(ace)));
    }
    match sid_of(ace) {
        Some(sid) if sid == creator_owner() => set_sid(&mut out, creators.owner?),
        Some(sid) if sid == creator_group() => set_sid(&mut out, creators.group?),
        _ => {}
    }
    Some(out)
}

/// What one entry of a parent's list gives a new child (a `container`
/// or not) of one of the object `types` (none: of no type), as Windows'
/// inheritance writes it (see the module's table): marked INHERITED if
/// `marked` (auto-inheritance); the child's own copy's rights mapped
/// with `mapping` (None: left as they are, for a caller that maps them
/// later).
pub fn inherit_ace(ace: &Ace, container: bool, types: &[Guid], creators: Creators, mapping: Option<Mapping>, marked: bool) -> Vec<Ace> {
    inherit_split(ace, container, types, creators, mapping, marked, true)
}

/// [`inherit_ace`], splitting an entry for its generic rights only if
/// `split_generic` (OTW keeps the entries a program set as it gave them
/// and maps them when it shows them; Windows mapped those that apply to
/// the object when they were set, so only inherit-only ones still hold
/// generic rights there).
pub fn inherit_split(ace: &Ace, container: bool, types: &[Guid], creators: Creators, mapping: Option<Mapping>, marked: bool, split_generic: bool) -> Vec<Ace> {
    let flags = ace.flags;
    if flags & (OBJECT_INHERIT | CONTAINER_INHERIT) == 0 {
        return Vec::new();
    }
    let id = if marked { acl::INHERITED } else { 0 };
    let audit = flags & AUDIT_FLAGS;
    let of_type = !matches!(inherited_object_type(ace), Some(t) if !types.contains(&t));
    let applies = of_type && if container { flags & CONTAINER_INHERIT != 0 } else { flags & OBJECT_INHERIT != 0 };
    let passes_on = container && flags & NO_PROPAGATE_INHERIT == 0;
    let own = |ace: &Ace| {
        effective(ace, mapping, creators).map(|mut own| {
            own.flags = id | audit;
            own
        })
    };
    let passed = |ace: &Ace| {
        let mut on = ace.clone();
        on.flags = id | audit | INHERIT_ONLY | (flags & (OBJECT_INHERIT | CONTAINER_INHERIT));
        on
    };
    match (applies, passes_on) {
        (true, true) if (split_generic && mask_of(ace) & GENERIC_ALL_BITS != 0 && maps(ace)) || names_creator(ace) => own(ace).into_iter().chain([passed(ace)]).collect(),
        (true, true) => {
            let mut both = ace.clone();
            both.flags = id | audit | (flags & (OBJECT_INHERIT | CONTAINER_INHERIT));
            vec![both]
        }
        (true, false) => own(ace).into_iter().collect(),
        (false, true) => vec![passed(ace)],
        (false, false) => Vec::new(),
    }
}

/// What a parent's whole list hands a new child down.
pub fn inherit_list(parent: &[Ace], container: bool, types: &[Guid], creators: Creators, mapping: Option<Mapping>, marked: bool) -> Vec<Ace> {
    parent.iter().flat_map(|ace| inherit_ace(ace, container, types, creators, mapping, marked)).collect()
}

/// A creator's own entries as the new object keeps them: generic rights
/// mapped in those that apply to it, in place (the windows-latest runner:
/// a folder made with `(A;OICI;GRGX;;;WD)` shows `(A;OICI;0x1200a9;;;WD)`,
/// testdata/namedsec-appcontainer-objects-windows.txt); CREATOR OWNER /
/// GROUP made the owner / group, and on a container that passes the entry
/// on, an inherit-only copy as it was kept beside it.
fn own_entries(aces: &[Ace], container: bool, creators: Creators, mapping: Mapping) -> Vec<Ace> {
    let mut out = Vec::new();
    for ace in aces {
        let flags = ace.flags;
        if flags & INHERIT_ONLY != 0 {
            out.push(ace.clone());
            continue;
        }
        let passes_on = container && flags & (OBJECT_INHERIT | CONTAINER_INHERIT) != 0;
        if names_creator(ace) && passes_on {
            if let Some(mut own) = effective(ace, Some(mapping), creators) {
                own.flags = flags & (acl::INHERITED | AUDIT_FLAGS);
                out.push(own);
            }
            let mut on = ace.clone();
            on.flags |= INHERIT_ONLY;
            out.push(on);
        } else if let Some(own) = effective(ace, Some(mapping), creators) {
            out.push(own);
        }
    }
    out
}

/// The token-side facts the computation needs.
pub struct Subject<'a> {
    pub token: &'a Token,
}

impl Subject<'_> {
    fn default_owner(&self) -> Sid {
        super::object_acl::default_owner(self.token)
    }

    fn primary_group(&self) -> Sid {
        sid::primary_group(&self.token.user.sid)
    }

    /// Whether the token may make `owner` an object's owner: its user,
    /// its default owner (Administrators, elevated), or anyone for an
    /// elevated administrator (SeRestorePrivilege).
    fn may_own(&self, owner: &Sid) -> bool {
        let token = self.token;
        token.is_admin() || (*owner == token.user.sid && !token.user_deny_only()) || *owner == self.default_owner()
    }

    /// TokenDefaultDacl.
    fn default_dacl(&self) -> Vec<Ace> {
        default_dacl(self.token)
    }
}

/// A token's default DACL (TokenDefaultDacl): one set on it
/// (SetTokenInformation), else as Windows makes it (the windows-latest
/// runner, testdata/namedsec-windows.txt): its default owner (the user;
/// Administrators, elevated) and SYSTEM all access, the logon SID read
/// and execute; LocalSystem's: SYSTEM all, Administrators read and
/// execute; an AppContainer's package all access too.
pub fn default_dacl(token: &Token) -> Vec<Ace> {
    if let Some(aces) = token.limits.default_dacl.as_deref().and_then(|dacl| acl::parse(dacl).ok()) {
        return aces;
    }
    const GENERIC_ALL: u32 = 0x1000_0000;
    const GENERIC_READ_EXECUTE: u32 = 0xA000_0000;
    let allow = |mask: u32, sid: Sid| Ace::new(acl::ACCESS_ALLOWED, 0, mask, sid);
    let system = Sid::parse(sid::LOCAL_SYSTEM).expect("well-known SIDs parse");
    let owner = super::object_acl::default_owner(token);
    let mut aces = if owner == system {
        vec![allow(GENERIC_ALL, system), allow(GENERIC_READ_EXECUTE, Sid::parse(sid::ADMINISTRATORS).expect("well-known SIDs parse"))]
    } else {
        vec![allow(GENERIC_ALL, owner), allow(GENERIC_ALL, system), allow(GENERIC_READ_EXECUTE, token.logon_sid())]
    };
    if let Some(app_container) = &token.limits.app_container {
        aces.push(allow(GENERIC_ALL, app_container.package.clone()));
    }
    aces
}

/// One access list's part in a new descriptor (DACL or SACL).
struct ListRule {
    auto: bool,
    defaulted: u16,
    protected: u16,
    auto_inherited: u16,
}

const DACL_RULE: ListRule = ListRule { auto: false, defaulted: SE_DACL_DEFAULTED, protected: SE_DACL_PROTECTED, auto_inherited: SE_DACL_AUTO_INHERITED };
const SACL_RULE: ListRule = ListRule { auto: false, defaulted: SE_SACL_DEFAULTED, protected: SE_SACL_PROTECTED, auto_inherited: SE_SACL_AUTO_INHERITED };

/// A new object's DACL or SACL and its control bits; None when neither
/// the creator nor the parent gives one (the caller's default).
fn new_list(rule: &ListRule, creator: Option<(&List, u16)>, parent: Option<&List>, container: bool, types: &[Guid], creators: Creators, mapping: Mapping, for_object: bool) -> Option<(List, u16)> {
    let explicit = creator.filter(|(list, control)| list.present() && (control & rule.defaulted == 0) && !for_object);
    let inherited = parent.and_then(List::entries).map(|aces| inherit_list(aces, container, types, creators, Some(mapping), rule.auto)).unwrap_or_default();
    let marked = if rule.auto { rule.auto_inherited } else { 0 };
    if let Some((list, control)) = explicit {
        let protected = control & rule.protected;
        return Some(match list {
            List::Entries(aces) if rule.auto && protected == 0 => {
                let own: Vec<Ace> = aces.iter().filter(|ace| ace.flags & acl::INHERITED == 0).cloned().collect();
                let mut all = own_entries(&own, container, creators, mapping);
                all.extend(inherited);
                (List::Entries(all), marked)
            }
            List::Entries(aces) => {
                let mut aces = own_entries(aces, container, creators, mapping);
                if rule.auto {
                    for ace in &mut aces {
                        ace.flags &= !acl::INHERITED;
                    }
                }
                (List::Entries(aces), protected | marked)
            }
            other => (other.clone(), protected | marked),
        });
    }
    if !inherited.is_empty() {
        return Some((List::Entries(inherited), marked));
    }
    match creator {
        Some((List::Entries(aces), _)) => Some((List::Entries(own_entries(aces, container, creators, mapping)), 0)),
        Some((List::Null, _)) => Some((List::Null, 0)),
        _ => None,
    }
}

/// What CreatePrivateObjectSecurityEx (and WithMultipleInheritance)
/// is asked for.
pub struct NewObject<'a> {
    pub parent: Option<&'a Descriptor>,
    pub creator: Option<&'a Descriptor>,
    /// The object's types (object entries' inherited object types).
    pub types: &'a [Guid],
    pub container: bool,
    pub flags: u32,
    pub mapping: Mapping,
}

/// RtlNewSecurityObjectWithMultipleInheritance: the new object's
/// descriptor (see the module's notes), or the Win32 error.
pub fn create(new: &NewObject, subject: &Subject) -> Result<Descriptor, u32> {
    let flags = new.flags;
    let creator = new.creator;
    let owner = match creator.and_then(|c| c.owner.clone()) {
        Some(owner) => {
            if flags & SEF_AVOID_OWNER_CHECK == 0 && !subject.may_own(&owner) {
                return Err(INVALID_OWNER);
            }
            owner
        }
        None => new.parent.and_then(|p| p.owner.clone()).filter(|_| flags & SEF_DEFAULT_OWNER_FROM_PARENT != 0).unwrap_or_else(|| subject.default_owner()),
    };
    let group = creator
        .and_then(|c| c.group.clone())
        .or_else(|| new.parent.and_then(|p| p.group.clone()).filter(|_| flags & SEF_DEFAULT_GROUP_FROM_PARENT != 0))
        .unwrap_or_else(|| subject.primary_group());
    let creators = Creators { owner: Some(&owner), group: Some(&group) };
    let for_object = flags & SEF_DEFAULT_DESCRIPTOR_FOR_OBJECT != 0;
    let mut control = 0;

    let dacl_rule = ListRule { auto: flags & SEF_DACL_AUTO_INHERIT != 0, ..DACL_RULE };
    let dacl = match new_list(&dacl_rule, creator.map(|c| (&c.dacl, c.control)), new.parent.map(|p| &p.dacl), new.container, new.types, creators, new.mapping, for_object) {
        Some((list, bits)) => {
            control |= bits;
            list
        }
        None => List::Entries(own_entries(&subject.default_dacl(), new.container, creators, new.mapping)),
    };

    // A creator's SACL with audit entries needs SeSecurityPrivilege, one
    // with a label above the token's level SeRelabelPrivilege.
    if let Some(List::Entries(aces)) = creator.map(|c| &c.sacl) {
        if flags & SEF_AVOID_PRIVILEGE_CHECK == 0 {
            if aces.iter().any(|ace| ace.kind != MANDATORY_LABEL) {
                return Err(PRIVILEGE_NOT_HELD);
            }
            let above = aces.iter().filter(|ace| ace.kind == MANDATORY_LABEL).filter_map(sid_of).any(|sid| sid.rid().unwrap_or(0) > subject.token.integrity_rid());
            if above {
                return Err(INVALID_LABEL);
            }
        }
    }
    let sacl_rule = ListRule { auto: flags & SEF_SACL_AUTO_INHERIT != 0, ..SACL_RULE };
    let mut sacl = match new_list(&sacl_rule, creator.map(|c| (&c.sacl, c.control)), new.parent.map(|p| &p.sacl), new.container, new.types, creators, new.mapping, for_object) {
        Some((list, bits)) => {
            control |= bits;
            list
        }
        None => List::Absent,
    };
    // SEF_MACL_*: the token's own level, with that policy, for any label.
    let policy = ((flags & SEF_MACL_NO_WRITE_UP != 0) as u32) | ((flags & SEF_MACL_NO_READ_UP != 0) as u32) << 1 | ((flags & SEF_MACL_NO_EXECUTE_UP != 0) as u32) << 2;
    if policy != 0 {
        let mut aces: Vec<Ace> = sacl.entries().map(|aces| aces.iter().filter(|ace| ace.kind != MANDATORY_LABEL).cloned().collect()).unwrap_or_default();
        let sid = subject.token.integrity();
        aces.push(Ace { kind: MANDATORY_LABEL, flags: 0, mask: 0, sid: None, body: [policy.to_le_bytes().as_slice(), &sid.to_bytes()].concat() });
        sacl = List::Entries(aces);
    }
    Ok(Descriptor { control, owner: Some(owner), group: Some(group), dacl, sacl })
}

/// RtlSetSecurityObjectEx: `object` with the parts `information` names
/// taken from `modification` (SetPrivateObjectSecurityEx). Under
/// SEF_DACL_AUTO_INHERIT a DACL keeps the entries the object inherited
/// and takes the modification's own ones, unless the modification is
/// protected (SE_DACL_PROTECTED or PROTECTED_DACL_SECURITY_INFORMATION):
/// then its entries are all the object's own and nothing is inherited.
/// Without it the DACL is the modification's. The SACL likewise
/// (SEF_SACL_AUTO_INHERIT); LABEL_SECURITY_INFORMATION changes only the
/// label entries.
pub fn set(object: &Descriptor, information: u32, modification: &Descriptor, flags: u32, mapping: Mapping, subject: &Subject) -> Result<Descriptor, u32> {
    let mut out = object.clone();
    if information & OWNER_SECURITY_INFORMATION != 0 {
        let owner = modification.owner.clone().ok_or(INVALID_OWNER)?;
        if flags & SEF_AVOID_OWNER_CHECK == 0 && !subject.may_own(&owner) {
            return Err(INVALID_OWNER);
        }
        out.owner = Some(owner);
        out.control &= !SE_OWNER_DEFAULTED;
    }
    if information & GROUP_SECURITY_INFORMATION != 0 {
        out.group = Some(modification.group.clone().ok_or(INVALID_PRIMARY_GROUP)?);
        out.control &= !SE_GROUP_DEFAULTED;
    }
    // (A modification's entries that pass on generic rights keep them for
    // what inherits them, as on a container.)
    let container = true;
    let creators_owner = out.owner.clone();
    let creators_group = out.group.clone();
    let creators = Creators { owner: creators_owner.as_ref(), group: creators_group.as_ref() };
    let merge = |old: &List, new: &List, rule: &ListRule, protect: bool, control: u16| -> (List, u16) {
        let mod_protected = modification.control & rule.protected != 0 || protect;
        let keep = control & !(rule.protected | rule.auto_inherited | rule.defaulted);
        match new {
            List::Entries(aces) if rule.auto => {
                if mod_protected {
                    let aces = own_entries(aces, container, creators, mapping)
                        .into_iter()
                        .map(|mut ace| {
                            ace.flags &= !acl::INHERITED;
                            ace
                        })
                        .collect();
                    (List::Entries(aces), keep | rule.protected | rule.auto_inherited)
                } else {
                    let own: Vec<Ace> = aces.iter().filter(|ace| ace.flags & acl::INHERITED == 0).cloned().collect();
                    let mut all = own_entries(&own, container, creators, mapping);
                    all.extend(old.entries().unwrap_or_default().iter().filter(|ace| ace.flags & acl::INHERITED != 0).cloned());
                    (List::Entries(all), keep | rule.auto_inherited)
                }
            }
            List::Entries(aces) => (List::Entries(own_entries(aces, container, creators, mapping)), keep | (modification.control & (rule.protected | rule.auto_inherited))),
            List::Null | List::Absent => (List::Null, keep | if mod_protected { rule.protected } else { 0 } | if rule.auto { rule.auto_inherited } else { 0 }),
        }
    };
    if information & DACL_SECURITY_INFORMATION != 0 {
        let rule = ListRule { auto: flags & SEF_DACL_AUTO_INHERIT != 0, ..DACL_RULE };
        let (dacl, control) = merge(&object.dacl, &modification.dacl, &rule, information & PROTECTED_DACL != 0, out.control);
        out.dacl = dacl;
        out.control = control;
    }
    if information & SACL_SECURITY_INFORMATION != 0 {
        let rule = ListRule { auto: flags & SEF_SACL_AUTO_INHERIT != 0, ..SACL_RULE };
        let (sacl, control) = merge(&object.sacl, &modification.sacl, &rule, information & PROTECTED_SACL != 0, out.control);
        out.sacl = sacl;
        out.control = control;
    } else if information & LABEL_SECURITY_INFORMATION != 0 {
        let mut aces: Vec<Ace> = out.sacl.entries().unwrap_or_default().iter().filter(|ace| ace.kind != MANDATORY_LABEL).cloned().collect();
        aces.extend(modification.sacl.entries().unwrap_or_default().iter().filter(|ace| ace.kind == MANDATORY_LABEL).cloned());
        out.sacl = List::Entries(aces);
    }
    Ok(out)
}

/// RtlConvertToAutoInheritSecurityObject: `current` (a descriptor kept
/// before auto-inheritance) with the entries it got from `parent` marked
/// INHERITED. A DACL already auto-inherited (or protected) stays as it
/// is. Its entries that are what the parent hands down (as entries
/// marked INHERITED would be) become inherited ones, after its own; if
/// not all of what the parent hands down is there, its DACL was set by
/// hand: it is kept as it is, protected. The SACL likewise.
pub fn convert_to_auto_inherit(parent: Option<&Descriptor>, current: &Descriptor, types: &[Guid], container: bool, mapping: Mapping) -> Descriptor {
    let mut out = current.clone();
    let creators = Creators { owner: current.owner.as_ref(), group: current.group.as_ref() };
    let convert = |list: &List, parent: Option<&List>, protected: u16, auto_inherited: u16, control: u16| -> (List, u16) {
        let List::Entries(aces) = list else {
            return (list.clone(), control);
        };
        if control & (auto_inherited | protected) != 0 {
            return (list.clone(), control | auto_inherited);
        }
        let expected = parent.and_then(List::entries).map(|p| inherit_list(p, container, types, creators, Some(mapping), false)).unwrap_or_default();
        let mut found = vec![false; aces.len()];
        let all_there = expected.iter().all(|want| {
            let hit = aces.iter().enumerate().find(|(i, ace)| !found[*i] && Ace { flags: ace.flags & !acl::INHERITED, ..(*ace).clone() } == *want);
            hit.map(|(i, _)| found[i] = true).is_some()
        });
        if !all_there {
            return (list.clone(), control | protected | auto_inherited);
        }
        let mut result: Vec<Ace> = aces.iter().zip(&found).filter(|(_, f)| !**f).map(|(ace, _)| ace.clone()).collect();
        result.extend(expected.into_iter().map(|mut ace| {
            ace.flags |= acl::INHERITED;
            ace
        }));
        (List::Entries(result), control | auto_inherited)
    };
    let (dacl, control) = convert(&current.dacl, parent.map(|p| &p.dacl), SE_DACL_PROTECTED, SE_DACL_AUTO_INHERITED, out.control);
    out.dacl = dacl;
    out.control = control;
    if out.sacl.present() {
        let (sacl, control) = convert(&current.sacl, parent.map(|p| &p.sacl), SE_SACL_PROTECTED, SE_SACL_AUTO_INHERITED, out.control);
        out.sacl = sacl;
        out.control = control;
    }
    out
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::*;
    use crate::win32::security::object_acl::{FILE_MAPPING, KEY_MAPPING};

    const ALL: u32 = OWNER_SECURITY_INFORMATION | GROUP_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION | SACL_SECURITY_INFORMATION;
    const ALICE: &str = "S-1-5-21-7-8-9-1000";

    fn alice(elevated: bool) -> Token {
        Token::user("Alice", Sid::parse(ALICE).unwrap(), true, "C:\\Users\\Alice", elevated)
    }

    fn bob() -> Token {
        Token::user("Bob", Sid::parse("S-1-5-21-7-8-9-1001").unwrap(), false, "C:\\Users\\Bob", false)
    }

    fn sd(text: &str) -> Descriptor {
        Descriptor::parse(&descriptor::from_sddl(text).unwrap_or_else(|| panic!("{text} parses"))).unwrap()
    }

    fn text(descriptor: &Descriptor) -> String {
        descriptor::to_sddl(&descriptor.to_bytes(), ALL).unwrap()
    }

    fn create_as(token: &Token, parent: Option<&str>, creator: Option<&str>, container: bool, flags: u32) -> Result<String, u32> {
        let (parent, creator) = (parent.map(sd), creator.map(sd));
        let new = NewObject { parent: parent.as_ref(), creator: creator.as_ref(), types: &[], container, flags, mapping: FILE_MAPPING };
        create(&new, &Subject { token }).map(|d| text(&d))
    }

    fn create_new(parent: Option<&str>, creator: Option<&str>, container: bool, flags: u32) -> String {
        create_as(&bob(), parent, creator, container, flags).unwrap()
    }

    fn inherited(sddl: &str) -> usize {
        sddl.matches("ID;").count()
    }

    #[test]
    fn firefox_moving_a_file_finds_the_inherited_entries_its_folder_gives() {
        // nsLocalFile::MoveTo (xul.dll): GetNamedSecurityInfo of the moved
        // file (owner, group, DACL) and of its new folder (DACL), then
        // CreatePrivateObjectSecurityEx(folder, file, &new, NULL, FALSE,
        // SEF_DACL_AUTO_INHERIT | SEF_AVOID_PRIVILEGE_CHECK |
        // SEF_AVOID_OWNER_CHECK, NULL, FILE mapping). As many inherited
        // entries as the file has: its DACL is left alone.
        let folder = "D:AI(A;OICIID;FA;;;BA)(A;OICIID;FA;;;SY)(A;OICIID;0x1200a9;;;BU)(A;ID;0x1301bf;;;AU)(A;OICIIOID;SDGXGWGR;;;AU)";
        let file = format!("O:{ALICE}G:{ALICE}D:AI(A;ID;FA;;;BA)(A;ID;FA;;;SY)(A;ID;0x1200a9;;;BU)(A;ID;0x1301bf;;;AU)");
        let new = create_new(Some(folder), Some(&file), false, 0x19);
        assert_eq!(new, format!("O:{ALICE}G:{ALICE}D:AI(A;ID;FA;;;BA)(A;ID;FA;;;SY)(A;ID;0x1200a9;;;BU)(A;ID;0x1301bf;;;AU)"));
        assert_eq!(inherited(&new), inherited(&file));
        // Moved from a folder that gave more: the counts differ, and
        // Firefox resets the DACL to inherit from the new folder.
        let elsewhere = format!("O:{ALICE}G:{ALICE}D:AI(A;;FA;;;{ALICE})(A;ID;FA;;;BA)(A;ID;FA;;;SY)(A;ID;FA;;;S-1-5-21-7-8-9-1001)");
        let new = create_new(Some("D:PAI(A;OICI;FA;;;SY)"), Some(&elsewhere), false, 0x19);
        assert_eq!(new, format!("O:{ALICE}G:{ALICE}D:AI(A;;FA;;;{ALICE})(A;ID;FA;;;SY)"), "its own entry, then the folder's");
        assert_ne!(inherited(&new), inherited(&elsewhere));
    }

    #[test]
    fn a_container_splits_generic_and_creator_entries_it_passes_on() {
        // As C:\ hands down to a folder made in it on Windows.
        let root = "D:PAI(A;OICIIO;GA;;;BA)(A;;FA;;;BA)(A;OICI;0x1200a9;;;BU)(A;OICIIO;SDGXGWGR;;;AU)(A;;LC;;;AU)(A;OICIIO;GA;;;CO)";
        let folder = create_new(Some(root), None, true, SEF_DACL_AUTO_INHERIT);
        assert_eq!(
            folder,
            "O:S-1-5-21-7-8-9-1001G:S-1-5-21-7-8-9-513D:AI(A;ID;FA;;;BA)(A;OICIIOID;GA;;;BA)(A;OICIID;0x1200a9;;;BU)(A;ID;0x1301bf;;;AU)(A;OICIIOID;SDGXGWGR;;;AU)(A;ID;FA;;;S-1-5-21-7-8-9-1001)(A;OICIIOID;GA;;;CO)"
        );
        // A file: only what applies to it, mapped, the owner for CO.
        let file = create_new(Some(root), None, false, SEF_DACL_AUTO_INHERIT);
        assert_eq!(file, "O:S-1-5-21-7-8-9-1001G:S-1-5-21-7-8-9-513D:AI(A;ID;FA;;;BA)(A;ID;0x1200a9;;;BU)(A;ID;0x1301bf;;;AU)(A;ID;FA;;;S-1-5-21-7-8-9-1001)");
        // Without auto-inheritance nothing is marked INHERITED.
        let plain = create_new(Some(root), None, false, 0);
        assert_eq!(plain, "O:S-1-5-21-7-8-9-1001G:S-1-5-21-7-8-9-513D:(A;;FA;;;BA)(A;;0x1200a9;;;BU)(A;;0x1301bf;;;AU)(A;;FA;;;S-1-5-21-7-8-9-1001)");
    }

    #[test]
    fn no_propagate_and_object_only_entries_reach_as_far_as_windows_lets_them() {
        let parent = "D:(A;CINP;FR;;;BU)(A;OI;FR;;;WD)(A;OINP;FW;;;AU)";
        assert!(create_new(Some(parent), None, true, 1).ends_with("D:AI(A;ID;FR;;;BU)(A;OIIOID;FR;;;WD)"));
        assert!(create_new(Some(parent), None, false, 1).ends_with("D:AI(A;ID;FR;;;WD)(A;ID;FW;;;AU)"));
    }

    #[test]
    fn a_creators_dacl_is_merged_only_under_auto_inheritance() {
        let parent = "D:PAI(A;OICI;FA;;;SY)";
        // Its own entries first, then the parent's; the ones it marked
        // inherited are dropped.
        let creator = "D:(A;;FR;;;WD)(A;ID;FA;;;BG)";
        assert!(create_new(Some(parent), Some(creator), false, 1).ends_with("D:AI(A;;FR;;;WD)(A;ID;FA;;;SY)"));
        // Protected: kept as it is, its entries its own.
        assert!(create_new(Some(parent), Some(&format!("D:P{}", &creator[2..])), false, 1).ends_with("D:PAI(A;;FR;;;WD)(A;;FA;;;BG)"));
        // Not auto-inheriting: the creator's DACL alone.
        assert!(create_new(Some(parent), Some(creator), false, 0).ends_with("D:(A;;FR;;;WD)(A;ID;FA;;;BG)"));
        // Generic rights in the creator's own entries are mapped.
        assert!(create_new(None, Some("D:(A;;GA;;;WD)"), false, 0).ends_with("D:(A;;FA;;;WD)"));
        // A NULL DACL stays one.
        assert!(create_new(Some(parent), Some("D:NO_ACCESS_CONTROL"), false, 1).ends_with("D:AINO_ACCESS_CONTROL"));
    }

    #[test]
    fn nothing_to_inherit_gives_the_tokens_default_dacl_mapped() {
        // (As Windows' default DACL: the owner, SYSTEM, the logon SID.)
        let logon = bob().logon_sid();
        assert_eq!(create_new(Some("D:(A;;FA;;;SY)"), None, false, 1), format!("O:S-1-5-21-7-8-9-1001G:S-1-5-21-7-8-9-513D:(A;;FA;;;S-1-5-21-7-8-9-1001)(A;;FA;;;SY)(A;;0x1200a9;;;{logon})"));
        let new = NewObject { parent: None, creator: None, types: &[], container: false, flags: 0, mapping: KEY_MAPPING };
        assert!(text(&create(&new, &Subject { token: &bob() }).unwrap()).ends_with(&format!("D:(A;;KA;;;S-1-5-21-7-8-9-1001)(A;;KA;;;SY)(A;;KR;;;{logon})")));
        // An elevated administrator's: Administrators, as Windows gave
        // (`D:(A;;GA;;;BA)(A;;GA;;;SY)(A;;GXGR;;;<logon>)`).
        let admin = alice(true);
        let dacl = acl::build(&default_dacl(&admin));
        assert_eq!(descriptor::to_sddl(&descriptor::build(None, None, None, Some(&dacl), 0), DACL_SECURITY_INFORMATION).unwrap(), format!("D:(A;;GA;;;BA)(A;;GA;;;SY)(A;;GXGR;;;{})", admin.logon_sid()));
    }

    #[test]
    fn owner_and_group_come_from_the_creator_the_parent_or_the_token() {
        // An elevated administrator's objects are the Administrators'.
        assert!(create_as(&alice(true), None, None, false, 0).unwrap().starts_with("O:BAG:S-1-5-21-7-8-9-513D:"));
        assert!(create_as(&alice(false), None, None, false, 0).unwrap().starts_with(&format!("O:{ALICE}G:S-1-5-21-7-8-9-513D:")));
        // From the parent, when asked.
        let parent = "O:SYG:SYD:(A;;FA;;;SY)";
        assert!(create_new(Some(parent), None, false, SEF_DEFAULT_OWNER_FROM_PARENT | SEF_DEFAULT_GROUP_FROM_PARENT).starts_with("O:SYG:SYD:"));
        // Another's owner: ERROR_INVALID_OWNER, unless the check is skipped.
        assert_eq!(create_as(&bob(), None, Some("O:SYD:(A;;FA;;;SY)"), false, 0), Err(INVALID_OWNER));
        assert!(create_as(&bob(), None, Some("O:SYD:(A;;FA;;;SY)"), false, SEF_AVOID_OWNER_CHECK).unwrap().starts_with("O:SYG:"));
        assert!(create_as(&alice(true), None, Some("O:SYD:(A;;FA;;;SY)"), false, 0).is_ok(), "an elevated administrator may");
    }

    #[test]
    fn labels_need_the_level_or_the_privilege_check_skipped() {
        let low = Token { limits: crate::win32::security::token::Limits { integrity: Some(super::super::token::LOW), ..Default::default() }, ..bob() };
        assert_eq!(create_as(&low, None, Some("S:(ML;;NW;;;ME)"), false, 0), Err(INVALID_LABEL));
        assert!(create_as(&low, None, Some("S:(ML;;NW;;;LW)"), false, 0).unwrap().ends_with("S:(ML;;NW;;;LW)"));
        assert!(create_as(&low, None, Some("S:(ML;;NW;;;ME)"), false, SEF_AVOID_PRIVILEGE_CHECK).is_ok());
        // SEF_MACL_*: the token's own level.
        assert!(create_as(&low, None, Some("S:(ML;;NW;;;ME)"), false, SEF_AVOID_PRIVILEGE_CHECK | SEF_MACL_NO_WRITE_UP | SEF_MACL_NO_READ_UP).unwrap().ends_with("S:(ML;;NWNR;;;LW)"));
        // A parent's inheritable label reaches the child.
        assert!(create_new(Some("S:AI(ML;OICI;NW;;;LW)"), None, false, SEF_SACL_AUTO_INHERIT).ends_with("S:AI(ML;ID;NW;;;LW)"));
    }

    /// An object ACE: allowed, `flags` (CI…), mask, an inherited object type.
    fn object_ace(flags: u8, inherited_type: Guid) -> Ace {
        let mut body = 0x1000_0000u32.to_le_bytes().to_vec();
        body.extend_from_slice(&2u32.to_le_bytes());
        body.extend_from_slice(&inherited_type);
        body.extend_from_slice(&Sid::parse("S-1-1-0").unwrap().to_bytes());
        Ace { kind: 5, flags, mask: 0, sid: None, body }
    }

    #[test]
    fn object_entries_apply_to_their_type_and_are_passed_on_otherwise() {
        let user = [7u8; 16];
        let parent = Descriptor { dacl: List::Entries(vec![object_ace(CONTAINER_INHERIT, user)]), ..Default::default() };
        let new_of = |types: &[Guid]| {
            let new = NewObject { parent: Some(&parent), creator: None, types, container: true, flags: 1, mapping: KEY_MAPPING };
            create(&new, &Subject { token: &bob() }).unwrap()
        };
        let List::Entries(aces) = new_of(&[user]).dacl else { panic!() };
        assert_eq!(aces.len(), 2, "split: generic rights");
        assert_eq!((aces[0].flags, mask_of(&aces[0])), (acl::INHERITED, KEY_MAPPING.all));
        assert_eq!(aces[1].flags, acl::INHERITED | INHERIT_ONLY | CONTAINER_INHERIT);
        let List::Entries(aces) = new_of(&[[9; 16]]).dacl else { panic!() };
        assert_eq!(aces.len(), 1);
        assert_eq!((aces[0].flags, mask_of(&aces[0])), (acl::INHERITED | INHERIT_ONLY | CONTAINER_INHERIT, 0x1000_0000));
        assert_eq!(acl_bytes(&aces)[0], 4, "ACL_REVISION_DS");
    }

    #[test]
    fn set_keeps_the_inherited_entries_under_auto_inheritance() {
        let object = sd(&format!("O:{ALICE}G:{ALICE}D:AI(A;;FR;;;WD)(A;ID;FA;;;SY)"));
        let token = bob();
        let subject = Subject { token: &token };
        // A new own entry; the modification's inherited one is ignored.
        let modification = sd("D:(A;;GA;;;BU)(A;ID;FA;;;BG)");
        let new = set(&object, DACL_SECURITY_INFORMATION, &modification, SEF_DACL_AUTO_INHERIT, FILE_MAPPING, &subject).unwrap();
        assert_eq!(text(&new), format!("O:{ALICE}G:{ALICE}D:AI(A;;FA;;;BU)(A;ID;FA;;;SY)"));
        // Protected: the modification's entries, all its own.
        let new = set(&object, DACL_SECURITY_INFORMATION | PROTECTED_DACL, &modification, SEF_DACL_AUTO_INHERIT, FILE_MAPPING, &subject).unwrap();
        assert!(text(&new).ends_with("D:PAI(A;;FA;;;BU)(A;;FA;;;BG)"), "{}", text(&new));
        // Without auto-inheritance: as given.
        let new = set(&object, DACL_SECURITY_INFORMATION, &modification, 0, FILE_MAPPING, &subject).unwrap();
        assert!(text(&new).ends_with("D:(A;;FA;;;BU)(A;ID;FA;;;BG)"), "{}", text(&new));
        // The owner: only one the token may set.
        assert_eq!(set(&object, OWNER_SECURITY_INFORMATION, &sd("O:SY"), 0, FILE_MAPPING, &subject), Err(INVALID_OWNER));
        let new = set(&object, OWNER_SECURITY_INFORMATION | GROUP_SECURITY_INFORMATION, &sd("O:S-1-5-21-7-8-9-1001G:BU"), 0, FILE_MAPPING, &subject).unwrap();
        assert!(text(&new).starts_with("O:S-1-5-21-7-8-9-1001G:BUD:AI(A;;FR;;;WD)"));
        // A label alone.
        let new = set(&object, LABEL_SECURITY_INFORMATION, &sd("S:(ML;;NW;;;LW)"), 0, FILE_MAPPING, &subject).unwrap();
        assert!(text(&new).ends_with("S:(ML;;NW;;;LW)"));
    }

    #[test]
    fn get_gives_the_parts_asked_for_and_bytes_round_trip() {
        let object = sd(&format!("O:{ALICE}G:BUD:PAI(A;;FA;;;SY)S:(ML;;NW;;;LW)"));
        assert_eq!(Descriptor::parse(&object.to_bytes()).unwrap(), object);
        assert_eq!(text(&object.select(DACL_SECURITY_INFORMATION)), "D:PAI(A;;FA;;;SY)");
        assert_eq!(text(&object.select(OWNER_SECURITY_INFORMATION | LABEL_SECURITY_INFORMATION)), format!("O:{ALICE}S:(ML;;NW;;;LW)"));
        assert_eq!(Descriptor::parse(&[0u8; 20]), None);
    }

    #[test]
    fn converting_marks_what_the_parent_handed_down() {
        let parent = sd("D:(A;OICI;FA;;;SY)(A;OICI;FR;;;BU)");
        // Pre-auto-inheritance: the parent's entries copied in, unmarked.
        let current = sd(&format!("O:{ALICE}D:(A;;FA;;;{ALICE})(A;;FA;;;SY)(A;;FR;;;BU)"));
        let new = convert_to_auto_inherit(Some(&parent), &current, &[], false, FILE_MAPPING);
        assert_eq!(text(&new), format!("O:{ALICE}D:AI(A;;FA;;;{ALICE})(A;ID;FA;;;SY)(A;ID;FR;;;BU)"));
        // Set by hand (the parent's entries not all there): protected.
        let current = sd(&format!("O:{ALICE}D:(A;;FA;;;{ALICE})(A;;FA;;;SY)"));
        let new = convert_to_auto_inherit(Some(&parent), &current, &[], false, FILE_MAPPING);
        assert_eq!(text(&new), format!("O:{ALICE}D:PAI(A;;FA;;;{ALICE})(A;;FA;;;SY)"));
        // Already auto-inherited: as it was.
        let current = sd("D:AI(A;ID;FA;;;SY)");
        assert_eq!(text(&convert_to_auto_inherit(Some(&parent), &current, &[], false, FILE_MAPPING)), "D:AI(A;ID;FA;;;SY)");
    }
}
