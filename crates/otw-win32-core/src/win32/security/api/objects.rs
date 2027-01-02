//! Security of files, keys and kernel objects: Get/SetSecurityInfo and their kin, descriptors for new objects, private objects and trustees.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) const INVALID_HANDLE: u32 = 6;


/// SE_OBJECT_TYPE: files and folders, registry keys (and their 32- and
/// 64-bit views), kernel objects.
pub const SE_FILE_OBJECT: u32 = 1;
pub const SE_REGISTRY_KEY: u32 = 4;
pub const SE_KERNEL_OBJECT: u32 = 6;
const SE_REGISTRY_WOW64_32KEY: u32 = 12;
const SE_REGISTRY_WOW64_64KEY: u32 = 13;
/// PROTECTED_DACL_SECURITY_INFORMATION: inherit nothing from above.
const PROTECTED_DACL: u32 = 0x8000_0000;
/// SE_DACL_PROTECTED in a descriptor's control.
const SE_DACL_PROTECTED: u16 = 0x1000;
/// ERROR_INVALID_ACL.
pub(super) const INVALID_ACL: u32 = 1336;

/// The object SetNamedSecurityInfo and GetNamedSecurityInfo name, of
/// SE_OBJECT_TYPE `kind`: a file or folder (relative to the current
/// folder), a key (`MACHINE\…`, `CURRENT_USER\…`), a named kernel
/// object. None for others, and for a kernel object nobody has.
pub fn named_object(ctx: &ApiContext, name: &str, kind: u32) -> Option<super::super::object_acl::Object> {
    use super::super::object_acl;
    match kind {
        SE_FILE_OBJECT => object_acl::file(&String::from_utf8_lossy(&crate::win32::crt::absolute(ctx, name.as_bytes()))),
        SE_REGISTRY_KEY | SE_REGISTRY_WOW64_32KEY | SE_REGISTRY_WOW64_64KEY => object_acl::named_key(&token(ctx), name),
        SE_KERNEL_OBJECT => {
            // `\BaseNamedObjects\X` is the global namespace's X.
            let name = match name.get(..18) {
                Some(start) if start.eq_ignore_ascii_case("\\BaseNamedObjects\\") => format!("Global\\{}", &name[18..]),
                _ => name.to_string(),
            };
            let key = crate::win32::kobj::object_key_to_open(ctx, &name);
            crate::win32::kobj::with(|k| k.named_id(&key)).map(object_acl::Object::Kernel)
        }
        _ => None,
    }
}

/// The object `handle` is, of SE_OBJECT_TYPE `kind`: a file OTW opened,
/// an open key, a shared event, mutex, semaphore or section.
pub fn handle_object(ctx: &ApiContext, handle: u32, kind: u32) -> Option<super::super::object_acl::Object> {
    use super::super::object_acl;
    match kind {
        SE_FILE_OBJECT => {
            let path = ctx.shared.borrow().file_paths.get(&handle).cloned()?;
            object_acl::file(&String::from_utf8_lossy(&crate::win32::crt::absolute(ctx, &path)))
        }
        SE_REGISTRY_KEY | SE_REGISTRY_WOW64_32KEY | SE_REGISTRY_WOW64_64KEY => crate::win32::registry::handle_path(handle).map(|path| object_acl::key(&path)),
        SE_KERNEL_OBJECT => {
            let pid = ctx.shared.borrow().pid;
            crate::win32::kobj::with(|k| k.object_id(pid, handle)).map(object_acl::Object::Kernel)
        }
        _ => None,
    }
}

/// A program's descriptor at `at` (either layout) as a self-relative one;
/// it and its parts at their whole addresses (#2028).
pub fn copy_descriptor(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: impl Into<u64>) -> Option<Vec<u8>> {
    let parts = descriptor_parts(ctx, memory, at)?;
    let owner = read_sid(memory, parts.owner);
    let group = read_sid(memory, parts.group);
    let mut list = |present: u16, at: u64| (parts.control & present != 0).then(|| if at == 0 { Vec::new() } else { read_acl(memory, at).unwrap_or_default() });
    let dacl = list(descriptor::SE_DACL_PRESENT, parts.dacl);
    let sacl = list(descriptor::SE_SACL_PRESENT, parts.sacl);
    let control = parts.control & !(descriptor::SE_SELF_RELATIVE | descriptor::SE_DACL_PRESENT | descriptor::SE_SACL_PRESENT);
    Some(descriptor::build(owner.as_ref(), group.as_ref(), sacl.as_deref(), dacl.as_deref(), control))
}

/// The object a handle of any kind is: a kernel object, a file, a key.
pub fn any_handle_object(ctx: &ApiContext, handle: u32) -> Option<super::super::object_acl::Object> {
    handle_object(ctx, handle, SE_KERNEL_OBJECT).or_else(|| handle_object(ctx, handle, SE_FILE_OBJECT)).or_else(|| handle_object(ctx, handle, SE_REGISTRY_KEY))
}

/// Whether the process's `handle` is an event with no name (one of its
/// own, that no other process was given): its descriptor is empty on
/// Windows (#2335).
pub fn unnamed_event(ctx: &ApiContext, handle: u32) -> bool {
    let local = matches!(ctx.shared.borrow().sync.objects.get(&handle), Some(crate::win32::sync::Object::Event { .. }));
    local && handle_object(ctx, handle, SE_KERNEL_OBJECT).is_none()
}

/// An ACL a program holds at `at`, as long as its header says.
pub(super) fn read_acl(memory: &mut dyn GuestMemory, at: impl Into<u64>) -> Option<Vec<u8>> {
    // (A whole address, #2019.)
    let at = at.into();
    let head = memory.read_bytes_at(at, 8)?;
    let size = u16::from_le_bytes([head[2], head[3]]) as usize;
    (size >= 8).then(|| memory.read_bytes_at(at, size)).flatten()
}

/// The ACL SetNamedSecurityInfo and SetSecurityInfo make of one whose
/// header does not hold together (a size under 8, ACEs past its size, a
/// revision of 0 or 1): an empty one, as long as its revision is not
/// above ACL_REVISION_DS (4); else None (ERROR_INVALID_ACL). WiX Burn
/// resets a per-user cached bundle's permissions with eight zero bytes
/// it never initialized, and Windows takes them (#1876; acl1876.c, run
/// 51532650365). The low-level calls (SetFileSecurity...) refuse them.
fn lenient_acl(memory: &mut dyn GuestMemory, at: u64) -> Option<Vec<u8>> {
    let revision = *memory.read_bytes_at(at, 1)?.first()?;
    (revision <= 4).then(|| super::super::acl::build(&[]))
}

/// SetSecurityInfo's and SetNamedSecurityInfo's work on a DACL alone:
/// see [`set_security`].
pub fn set_object_dacl(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: Option<super::super::object_acl::Object>, information: u32, dacl: impl Into<u64>) -> u32 {
    set_security(ctx, memory, object, information & !(descriptor::OWNER_SECURITY_INFORMATION | descriptor::LABEL_SECURITY_INFORMATION), [0, dacl.into(), 0], None)
}

/// UNPROTECTED_DACL_SECURITY_INFORMATION: inherit from above again.
const UNPROTECTED_DACL: u32 = 0x2000_0000;
/// ERROR_INVALID_OWNER, ERROR_INVALID_LABEL.
pub(super) const INVALID_OWNER: u32 = 1307;
pub(super) const INVALID_LABEL: u32 = 1347;

/// What SetNamedSecurityInfo and SetSecurityInfo (`low_level` None), and
/// SetFileSecurity, SetKernelObjectSecurity and RegSetKeySecurity
/// (Some: the descriptor's control) do to `object` with the parts
/// `information` names, at `[owner, dacl, sacl]` (#421, #452):
/// - DACL_SECURITY_INFORMATION: the ACL at `dacl` (0: a NULL DACL)
///   becomes its DACL. Set by name or handle, it is protected from
///   inheritance with PROTECTED_DACL_SECURITY_INFORMATION, inherits again
///   with UNPROTECTED_DACL_SECURITY_INFORMATION, else stays as it was;
///   the entries marked INHERITED in it are what the folders above hand
///   down, worked out again (a protected one keeps them as its own). Set
///   from a descriptor (SetFileSecurity…), it is kept as it is and
///   inherits nothing, as Windows' low-level calls do, unless the
///   descriptor asks for inheritance (SE_DACL_AUTO_INHERIT_REQ).
/// - OWNER_SECURITY_INFORMATION: the SID at `owner`, if the token may
///   make it the owner (its user; any, for an elevated administrator),
///   else ERROR_INVALID_OWNER.
/// - LABEL_SECURITY_INFORMATION: the mandatory label in the SACL at
///   `sacl` (none there, or no SACL: it has none of its own), handed down
///   as its entry's flags say; ERROR_INVALID_LABEL for a label above the
///   token's own level, as Windows refuses one without SeRelabelPrivilege.
///
/// Objects OTW keeps nothing for (None) take it as before, without a
/// word. ERROR_ACCESS_DENIED when the process may not change it
/// (`access::may_change_security`, #530: its owner, an elevated
/// administrator, or one granted WRITE_DAC). Nothing changes unless all
/// of it can. The error is the value. The addresses are whole: a 64-bit
/// program's may be above 4 GiB (#2028).
pub fn set_security(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: Option<super::super::object_acl::Object>, information: u32, [owner_at, dacl_at, sacl_at]: [u64; 3], low_level: Option<u16>) -> u32 {
    use super::super::object_acl::{self, Object};
    const OWNER: u32 = descriptor::OWNER_SECURITY_INFORMATION;
    const DACL: u32 = descriptor::DACL_SECURITY_INFORMATION;
    const LABEL: u32 = descriptor::LABEL_SECURITY_INFORMATION;
    if information & (OWNER | DACL | LABEL) == 0 {
        return 0;
    }
    let Some(object) = object else {
        return 0;
    };
    let token = token(ctx);
    if !super::super::access::may_change_security(&token, &object) {
        if std::env::var_os("OTW_TRACE_ACCESS").is_some() {
            eprintln!("[access] {} may not change the security of {object:?}", token.user.name);
        }
        return super::super::access::ACCESS_DENIED;
    }
    let file_or_key = matches!(object, Object::File(_) | Object::Key(_));
    // Everything is read and checked before anything changes.
    let dacl = if information & DACL == 0 {
        None
    } else if dacl_at == 0 {
        Some(None)
    } else {
        match read_acl(memory, dacl_at) {
            Some(bytes) if super::super::acl::parse(&bytes).is_ok() => Some(Some(bytes)),
            _ => match lenient_acl(memory, dacl_at).filter(|_| low_level.is_none()) {
                Some(empty) => Some(Some(empty)),
                None => return INVALID_ACL,
            },
        }
    };
    let owner = if information & OWNER == 0 {
        None
    } else {
        match read_sid(memory, owner_at) {
            Some(sid) if token.is_admin() || (sid == token.user.sid && !token.user_deny_only()) || sid == object_acl::default_owner(&token) => Some(sid),
            _ => return INVALID_OWNER,
        }
    };
    let label = if information & LABEL == 0 {
        None
    } else {
        let label = if sacl_at == 0 { None } else { read_acl(memory, sacl_at).as_deref().and_then(object_acl::label_of) };
        if label.is_some_and(|label| label.rid > token.integrity_rid()) {
            return INVALID_LABEL;
        }
        Some(label)
    };
    // A file, folder or key whose owner OTW does not know yet: whoever
    // first sets its DACL (it may, so it can write there) is taken for
    // it, so that an elevated program's folder is the administrators', and
    // a user who shuts a key of theirs may open it again (#530, #538).
    if file_or_key && object_acl::owner(&object).is_none() {
        object_acl::set_owner(object.clone(), owner.clone().unwrap_or_else(|| object_acl::default_owner(&token)));
    }
    if let Some(owner) = owner {
        object_acl::set_owner(object.clone(), owner);
    }
    if let Some(dacl) = dacl {
        let (protected, control, inherit) = match low_level {
            // As it is: nothing inherited into it.
            Some(control) if file_or_key && control & descriptor::SE_DACL_AUTO_INHERIT_REQ == 0 => {
                (true, control & (descriptor::SE_DACL_PROTECTED | descriptor::SE_DACL_AUTO_INHERITED), false)
            }
            Some(control) => {
                let protected = control & descriptor::SE_DACL_PROTECTED != 0;
                (protected, object_acl::default_control(protected), true)
            }
            None => {
                let protected = if information & PROTECTED_DACL != 0 {
                    true
                } else if information & UNPROTECTED_DACL != 0 {
                    false
                } else {
                    object_acl::shown_protected(&object)
                };
                (protected, object_acl::default_control(protected), true)
            }
        };
        let dacl = match dacl {
            Some(bytes) if inherit && file_or_key => {
                let aces = super::super::acl::parse(&bytes).unwrap_or_default();
                let aces: Vec<super::super::acl::Ace> = if protected {
                    aces.into_iter().map(|mut ace| {
                        ace.flags &= !super::super::acl::INHERITED;
                        ace
                    }).collect()
                } else {
                    aces.into_iter().filter(|ace| ace.flags & super::super::acl::INHERITED == 0).collect()
                };
                Some(super::super::acl::build(&aces))
            }
            other => other,
        };
        if let Err(code) = object_acl::set_shown(object.clone(), dacl.as_deref(), protected, control) {
            return code;
        }
    }
    match label {
        Some(Some(label)) => object_acl::set_label(object, label),
        Some(None) => object_acl::remove_label(&object),
        None => {}
    }
    0
}

/// [`set_security`] without the check: an object just made, its DACL at
/// `dacl` (0: NULL) with the descriptor's `control`.
fn store_dacl(memory: &mut dyn GuestMemory, object: super::super::object_acl::Object, protected: bool, control: u16, dacl: impl Into<u64>) -> u32 {
    let dacl = dacl.into();
    let bytes = if dacl == 0 {
        None
    } else {
        match read_acl(memory, dacl) {
            Some(bytes) => Some(bytes),
            None => return INVALID_ACL,
        }
    };
    match super::super::object_acl::set_shown(object, bytes.as_deref(), protected, control & (descriptor::SE_DACL_PROTECTED | descriptor::SE_DACL_AUTO_INHERITED)) {
        Ok(()) => 0,
        Err(code) => code,
    }
}

/// [`set_security`] from a security descriptor (SetFileSecurity,
/// SetKernelObjectSecurity, RegSetKeySecurity): its owner, its DACL (none
/// present: a NULL DACL), its SACL's label, as `information` asks. The
/// descriptor and its parts at their whole addresses (#2028: a 64-bit
/// program's above 4 GiB were cut to their low halves).
pub fn set_from_descriptor(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: Option<super::super::object_acl::Object>, information: u32, at: impl Into<u64>) -> u32 {
    let Some(parts) = descriptor_parts(ctx, memory, at) else {
        return INVALID_SECURITY_DESCR;
    };
    let present = |bit: u16, at: u64| if parts.control & bit != 0 { at } else { 0 };
    let dacl = present(descriptor::SE_DACL_PRESENT, parts.dacl);
    let sacl = present(descriptor::SE_SACL_PRESENT, parts.sacl);
    set_security(ctx, memory, object, information, [parts.owner, dacl, sacl], Some(parts.control))
}

/// The self-relative descriptor GetNamedSecurityInfo, GetSecurityInfo,
/// GetFileSecurity and RegGetKeySecurity give for `object`, with the
/// parts `information` asks for (#452). A file, folder or key: what
/// Windows would show ([`super::super::object_acl::view`]): its DACL with what
/// is handed down to it, its owner, its label. A kernel object (or one
/// OTW does not know): the DACL kept for it (else a NULL one), its owner
/// if known (else the user), its label.
pub fn shown_descriptor(ctx: &ApiContext, object: Option<&super::super::object_acl::Object>, information: u32) -> Vec<u8> {
    use super::super::object_acl;
    let token = token(ctx);
    let user = token.user.sid.clone();
    let group = sid::primary_group(&user);
    let place = object.and_then(|object| super::super::access::place(&token, object).map(|place| (object, place)));
    let (owner, dacl, control, label) = match place {
        Some((object, place)) => {
            let view = object_acl::view(object, &place);
            (view.owner, view.dacl.map(|aces| super::super::acl::build(&aces)), view.control, view.label)
        }
        None => {
            let dacl = object.and_then(object_acl::dacl).flatten();
            let owner = object.and_then(object_acl::owner).unwrap_or(user);
            let label = object.and_then(object_acl::label).map(|label| label.ace(label.flags()));
            let control = if object.is_some_and(object_acl::protected) { descriptor::SE_DACL_PROTECTED } else { 0 };
            (owner, dacl, control, label)
        }
    };
    let wants = |bit: u32| information & bit != 0;
    let sacl = label.filter(|_| wants(descriptor::LABEL_SECURITY_INFORMATION)).map(|ace| super::super::acl::build(&[ace]));
    let dacl = wants(descriptor::DACL_SECURITY_INFORMATION).then(|| dacl.unwrap_or_default());
    let mut control = if dacl.is_some() { control & (descriptor::SE_DACL_PROTECTED | descriptor::SE_DACL_AUTO_INHERITED) } else { 0 };
    if sacl.is_some() {
        control |= descriptor::SE_SACL_AUTO_INHERITED;
    }
    descriptor::build(
        wants(descriptor::OWNER_SECURITY_INFORMATION).then_some(&owner),
        wants(descriptor::GROUP_SECURITY_INFORMATION).then_some(&group),
        sacl.as_deref(),
        dacl.as_deref(),
        control,
    )
}

/// Whether the file or folder `name` names is not there (GetNamedSecurity
/// Info and GetFileSecurity: ERROR_FILE_NOT_FOUND). One OTW cannot look
/// for (not on a drive it has) is taken to be there.
pub(super) fn file_missing(ctx: &ApiContext, name: &str) -> bool {
    let path = crate::win32::crt::absolute(ctx, name.as_bytes());
    crate::win32::crt::host_path(&path).is_some_and(|host| std::fs::metadata(host).is_err())
}

/// A named kernel object made with SECURITY_ATTRIBUTES at `attributes`
/// (0: none), after it was given the security Windows gives one made
/// without (`kobj::secure_default`): its descriptor's DACL, if the
/// descriptor has one (SE_DACL_PRESENT; a NULL one opens it to all), is
/// the object's, and its SACL's mandatory label, if any, its label
/// (#421, #438). A descriptor with no DACL (a label only, say) keeps the
/// default one, as on Windows.
pub fn secure_new_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: super::super::object_acl::Object, attributes: impl Into<u64>) {
    // The SECURITY_ATTRIBUTES, its descriptor and the descriptor's ACLs
    // at their whole addresses: a 64-bit program's may be above 4 GiB
    // (#2019).
    let attributes = attributes.into();
    let ptr = u64::from(crate::win32::ptr_size(ctx));
    let descriptor = if attributes == 0 { 0 } else { memory.read_ptr_at(attributes + ptr).unwrap_or(0) };
    let Some(parts) = descriptor_parts(ctx, memory, descriptor) else {
        return;
    };
    if parts.control & descriptor::SE_DACL_PRESENT != 0 {
        let _ = store_dacl(memory, object.clone(), parts.control & SE_DACL_PROTECTED != 0, parts.control, parts.dacl);
    }
    if parts.control & descriptor::SE_SACL_PRESENT != 0 && parts.sacl != 0 {
        if let Some(label) = read_acl(memory, parts.sacl).as_deref().and_then(super::super::object_acl::label_of) {
            super::super::object_acl::set_label(object, label);
        }
    }
}

/// What a new file, folder or registry key gets from its
/// SECURITY_ATTRIBUTES and its creator's token, read from the program's
/// memory while the process's lock is held (#3067).
pub struct NewSecurity {
    owner: Sid,
    /// Present in the descriptor: `(dacl, control)`, or `Err` when the
    /// ACL could not be read.
    dacl: Option<(Result<Option<Vec<u8>>, ()>, u16)>,
    label: Option<super::super::object_acl::Label>,
}

impl NewSecurity {
    /// Read the SECURITY_ATTRIBUTES at `attributes` (0: none; the
    /// attributes, descriptor and parts at their whole addresses, #2028).
    pub fn read(ctx: &ApiContext, memory: &mut dyn GuestMemory, attributes: impl Into<u64>) -> Self {
        use super::super::object_acl;
        let attributes = attributes.into();
        let token = token(ctx);
        let ptr = u64::from(crate::win32::ptr_size(ctx));
        let descriptor = if attributes == 0 { 0 } else { memory.read_ptr_at(attributes + ptr).unwrap_or(0) };
        let parts = descriptor_parts(ctx, memory, descriptor);
        let owner = parts
            .as_ref()
            .and_then(|parts| read_sid(memory, parts.owner))
            .filter(|owner| token.is_admin() || (*owner == token.user.sid && !token.user_deny_only()))
            .unwrap_or_else(|| object_acl::default_owner(&token));
        let mut dacl = None;
        let mut label = None;
        if let Some(parts) = parts {
            if parts.control & descriptor::SE_DACL_PRESENT != 0 {
                let bytes = if parts.dacl == 0 { Ok(None) } else { read_acl(memory, parts.dacl).map(Some).ok_or(()) };
                let control = parts.control & (descriptor::SE_DACL_PROTECTED | descriptor::SE_DACL_AUTO_INHERITED);
                dacl = Some((bytes, control));
            }
            if parts.control & descriptor::SE_SACL_PRESENT != 0 && parts.sacl != 0 {
                label = read_acl(memory, parts.sacl).as_deref().and_then(object_acl::label_of).filter(|label| label.rid <= token.integrity_rid());
            }
        }
        Self { owner, dacl, label }
    }

    /// Keep it for `object`.
    pub fn apply(&self, object: super::super::object_acl::Object) {
        use super::super::object_acl;
        if let Some((bytes, control)) = &self.dacl {
            if let Ok(bytes) = bytes {
                // Inherits nothing; shown as its descriptor has it (#452).
                let _ = object_acl::set_shown(object.clone(), bytes.as_deref(), true, *control);
            }
            object_acl::set_owner(object.clone(), self.owner.clone());
        }
        if let Some(label) = self.label {
            object_acl::set_label(object.clone(), label);
        }
        object_acl::created(object, self.owner.clone());
    }

    /// Keep it for the file or folder about to be made at `host`, and
    /// write any DACL or label change to the journal before the drive
    /// makes the object (#3067).
    pub fn apply_to_host(&self, host: &std::path::Path) {
        if let Some(object) = crate::win32::crt::object_of_host(host) {
            self.apply(object);
            super::super::kept_writer::settle();
        }
    }
}

/// A file or folder `guest` that the process just made (CreateDirectory,
/// CreateFile making a new one), with the SECURITY_ATTRIBUTES at
/// `attributes` (0: none) (#530, #452). Its owner is its descriptor's
/// if the token may make it so (its user; anyone, for an elevated
/// administrator, who holds SeRestorePrivilege), else the token's
/// default owner. A descriptor with a DACL gives it that
/// DACL and nothing inherited (the windows-latest runner, #452:
/// CreateFile and CreateDirectory with a descriptor inherit nothing); a
/// mandatory label in its SACL, if no higher than the process's own
/// level, is its label. Without one it inherits what the folders above
/// it hand down.
pub fn secure_new_file(ctx: &ApiContext, memory: &mut dyn GuestMemory, guest: &[u8], attributes: impl Into<u64>) {
    let Some(object) = super::super::object_acl::file(&String::from_utf8_lossy(&crate::win32::crt::absolute(ctx, guest))) else {
        return;
    };
    NewSecurity::read(ctx, memory, attributes).apply(object);
}

/// A registry key at `path` (its root spelled out) that RegCreateKeyEx
/// just made, with the SECURITY_ATTRIBUTES at `attributes` (#538, #452):
/// as [`secure_new_file`], its descriptor's DACL (nothing inherited),
/// owner and label are kept.
pub fn secure_new_key(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: &[String], attributes: impl Into<u64>) {
    NewSecurity::read(ctx, memory, attributes).apply(super::super::object_acl::key(path));
}

/// A program's descriptor at `at` taken apart (None for no pointer;
/// ERROR_INVALID_SECURITY_DESCR for one that is not a descriptor).
fn private_descriptor(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u64) -> Result<Option<super::super::private::Descriptor>, u32> {
    if at == 0 {
        return Ok(None);
    }
    copy_descriptor(ctx, memory, at).and_then(|bytes| super::super::private::Descriptor::parse(&bytes)).map(Some).ok_or(INVALID_SECURITY_DESCR)
}

/// A GENERIC_MAPPING a program passes.
fn generic_mapping(memory: &mut dyn GuestMemory, at: u64) -> Result<super::super::object_acl::Mapping, u32> {
    let words = memory.read_bytes_at(at, 16).filter(|_| at != 0).ok_or(NOACCESS)?;
    let word = |i: usize| u32::from_le_bytes([words[i * 4], words[i * 4 + 1], words[i * 4 + 2], words[i * 4 + 3]]);
    Ok(super::super::object_acl::Mapping { read: word(0), write: word(1), execute: word(2), all: word(3) })
}

/// The token a private-security call names: none, the calling thread's
/// effective one; else the handle's.
fn private_token(ctx: &ApiContext, handle: u32) -> Result<Token, u32> {
    if handle == 0 {
        return Ok(super::super::handles::effective(ctx));
    }
    token_of(ctx, handle).ok_or(INVALID_HANDLE)
}

/// A descriptor made for the program, in a block of the process heap
/// (DestroyPrivateObjectSecurity frees it), its address put at `out`.
fn give_descriptor(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u64, descriptor: &super::super::private::Descriptor) -> Result<(), u32> {
    let bytes = descriptor.to_bytes();
    let block = alloc(ctx, bytes.len() as u32);
    if block == 0 {
        return Err(8); // ERROR_NOT_ENOUGH_MEMORY
    }
    let _ = memory.write_bytes(block, &bytes);
    memory.write_ptr_at(out, u64::from(block)).ok_or(NOACCESS)
}

/// CreatePrivateObjectSecurity, ...Ex, ...WithMultipleInheritance,
/// SetPrivateObjectSecurity(Ex), GetPrivateObjectSecurity,
/// DestroyPrivateObjectSecurity, ConvertToAutoInheritPrivateObject
/// Security: descriptors a program keeps for objects of its own,
/// worked out as Windows does (`private`). Firefox asks
/// CreatePrivateObjectSecurityEx after moving a file, to see whether
/// the file's inherited entries are what its new folder hands down.
pub(super) fn private_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Result<(), u32> {
    use super::super::private;
    let ptr = u64::from(crate::win32::ptr_size(ctx));
    // The pointers whole: a 64-bit program's may be above 4 GiB (#2028).
    let w = |index: usize| crate::win32::x64::whole_arg(ctx, args, index);
    match name {
        // (parent, creator, &new, [object type(s), count,] container,
        // [flags,] token, &GENERIC_MAPPING)
        "CreatePrivateObjectSecurity" | "CreatePrivateObjectSecurityEx" | "CreatePrivateObjectSecurityWithMultipleInheritance" => {
            let (types, container, flags, token, mapping) = match name {
                "CreatePrivateObjectSecurity" => (Vec::new(), args[3], 0, args[4], w(5)),
                "CreatePrivateObjectSecurityEx" => {
                    let types = if w(3) == 0 { Vec::new() } else { vec![memory.read_bytes_at(w(3), 16).ok_or(NOACCESS)?] };
                    (types, args[4], args[5], args[6], w(7))
                }
                _ => {
                    let mut types = Vec::new();
                    for i in 0..u64::from(args[4].min(256)) {
                        let at = memory.read_ptr_at(w(3) + i * ptr).unwrap_or(0);
                        types.push(memory.read_bytes_at(at, 16).filter(|_| at != 0).ok_or(NOACCESS)?);
                    }
                    (types, args[5], args[6], args[7], w(8))
                }
            };
            let types: Vec<private::Guid> = types.into_iter().map(|g| g.try_into().unwrap_or([0; 16])).collect();
            if w(2) == 0 {
                return Err(NOACCESS);
            }
            let parent = private_descriptor(ctx, memory, w(0))?;
            let creator = private_descriptor(ctx, memory, w(1))?;
            let mapping = generic_mapping(memory, mapping)?;
            let token = private_token(ctx, token)?;
            let request = private::NewObject { parent: parent.as_ref(), creator: creator.as_ref(), types: &types, container: container & 0xFF != 0, flags, mapping };
            let new = private::create(&request, &private::Subject { token: &token })?;
            give_descriptor(ctx, memory, w(2), &new)
        }
        // (information, modification, &object's descriptor, [flags,]
        // &GENERIC_MAPPING, token): the object's descriptor replaced.
        "SetPrivateObjectSecurity" | "SetPrivateObjectSecurityEx" => {
            let (flags, mapping, token) = if name.ends_with("Ex") { (args[3], w(4), args[5]) } else { (0, w(3), args[4]) };
            let object_at = memory.read_ptr_at(w(2)).filter(|_| w(2) != 0).ok_or(NOACCESS)?;
            let object = private_descriptor(ctx, memory, object_at)?.ok_or(INVALID_SECURITY_DESCR)?;
            let modification = private_descriptor(ctx, memory, w(1))?.ok_or(INVALID_SECURITY_DESCR)?;
            let mapping = generic_mapping(memory, mapping)?;
            let token = private_token(ctx, token)?;
            let new = private::set(&object, args[0], &modification, flags, mapping, &private::Subject { token: &token })?;
            give_descriptor(ctx, memory, w(2), &new)?;
            // (A block of the process heap: OTW gave it.)
            ctx.shared.borrow_mut().heap.free(object_at as u32);
            Ok(())
        }
        // (descriptor, information, buffer, its length, &needed)
        "GetPrivateObjectSecurity" => {
            let object = private_descriptor(ctx, memory, w(0))?.ok_or(INVALID_SECURITY_DESCR)?;
            let bytes = object.select(args[1]).to_bytes();
            if w(4) != 0 {
                let _ = memory.write_u32_at(w(4), bytes.len() as u32);
            }
            if args[3] < bytes.len() as u32 || w(2) == 0 {
                return Err(INSUFFICIENT_BUFFER);
            }
            memory.write_bytes_at(w(2), &bytes).ok_or(NOACCESS)
        }
        // (&descriptor)
        "DestroyPrivateObjectSecurity" => {
            let at = memory.read_ptr_at(w(0)).filter(|_| w(0) != 0).unwrap_or(0) as u32;
            if at != 0 {
                ctx.shared.borrow_mut().heap.free(at);
            }
            Ok(())
        }
        // (parent, current, &new, object type, is a directory (BOOLEAN),
        // &GENERIC_MAPPING)
        "ConvertToAutoInheritPrivateObjectSecurity" => {
            let parent = private_descriptor(ctx, memory, w(0))?;
            let current = private_descriptor(ctx, memory, w(1))?.ok_or(INVALID_SECURITY_DESCR)?;
            let types: Vec<private::Guid> = if w(3) == 0 { Vec::new() } else { vec![memory.read_bytes_at(w(3), 16).ok_or(NOACCESS)?.try_into().unwrap_or([0; 16])] };
            let mapping = generic_mapping(memory, w(5))?;
            let new = private::convert_to_auto_inherit(parent.as_ref(), &current, &types, args[4] & 0xFF != 0, mapping);
            give_descriptor(ctx, memory, w(2), &new)
        }
        _ => Err(CALL_NOT_IMPLEMENTED),
    }
}

/// SetEntriesInAcl's work: the trustees read, the entries applied to the
/// old ACL, the result in a LocalAlloc'd block.
/// A TRUSTEE at `at`: no multiple trustee, form `form` (0 a SID, 1 a
/// name), of unknown type, naming `name`.
/// `at` and `name` whole (a 64-bit program's above 4 GiB, #2028).
pub(super) fn build_trustee(memory: &mut dyn GuestMemory, at: u64, ptr: u32, form: u32, name: u64) {
    let ptr = u64::from(ptr);
    let _ = memory.write_ptr_at(at, 0);
    let _ = memory.write_u32_at(at + ptr, 0); // NO_MULTIPLE_TRUSTEE
    let _ = memory.write_u32_at(at + ptr + 4, form);
    let _ = memory.write_u32_at(at + ptr + 8, 0); // TRUSTEE_IS_UNKNOWN
    let _ = memory.write_ptr_at(at + ptr + 12 + if ptr == 8 { 4 } else { 0 }, name);
}

/// The SID of the TRUSTEE at `at` (multiple trustee, its operation, form,
/// type, name): ERROR_NONE_MAPPED for a name no account has,
/// ERROR_INVALID_PARAMETER for what names none. It and what it points
/// to at their whole addresses (#2028).
pub(super) fn trustee_sid(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u64, wide: bool) -> Result<Sid, u32> {
    let ptr = u64::from(crate::win32::ptr_size(ctx));
    let multiple = memory.read_ptr_at(at).unwrap_or(0);
    let form = memory.read_u32_at(at + ptr + 4).unwrap_or(0);
    let name = memory.read_ptr_at(at + ptr + 12 + if ptr == 8 { 4 } else { 0 }).unwrap_or(0);
    if multiple != 0 {
        return Err(INVALID_PARAMETER);
    }
    let sid = match form {
        // TRUSTEE_IS_SID
        0 => read_sid(memory, name),
        // TRUSTEE_IS_NAME: an account, or CURRENT_USER.
        1 => {
            let token = token(ctx);
            let text = read_text(memory, name, wide);
            if text.eq_ignore_ascii_case("CURRENT_USER") {
                Some(token.user.sid.clone())
            } else {
                sid_of_name(&token, &text).map(|(sid, _, _)| sid)
            }
            .ok_or(NONE_MAPPED)
            .map(Some)?
        }
        // TRUSTEE_IS_OBJECTS_AND_SID: the SID after the two GUIDs.
        3 => {
            let sid = memory.read_ptr_at(name + if ptr == 8 { 40 } else { 36 }).unwrap_or(0);
            read_sid(memory, sid)
        }
        _ => None,
    };
    sid.ok_or(INVALID_PARAMETER)
}

/// The `count` EXPLICIT_ACCESS entries at `list` (permissions, mode,
/// inheritance, then the TRUSTEE).
pub(super) fn explicit_entries(ctx: &ApiContext, memory: &mut dyn GuestMemory, count: u32, list: u64, wide: bool) -> Result<Vec<super::super::acl::Entry>, u32> {
    let ptr = crate::win32::ptr_size(ctx);
    let (entry_size, trustee) = if ptr == 8 { (48, 16) } else { (32, 12) };
    let mut entries = Vec::new();
    for index in 0..u64::from(count.min(1024)) {
        let at = list + index * entry_size;
        let read = |memory: &mut dyn GuestMemory, offset: u64| memory.read_u32_at(at + offset).unwrap_or(0);
        let (permissions, mode, inheritance) = (read(memory, 0), read(memory, 4), read(memory, 8));
        let trustee = trustee_sid(ctx, memory, at + trustee, wide)?;
        entries.push(super::super::acl::Entry { permissions, mode, inheritance, trustee });
    }
    Ok(entries)
}

pub(super) fn set_entries_in_acl(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], wide: bool) -> Result<u32, u32> {
    use super::super::acl;
    // (The entries and the old ACL whole, #2028.)
    let w = |index: usize| crate::win32::x64::whole_arg(ctx, args, index);
    let entries = explicit_entries(ctx, memory, args[0], w(1), wide)?;
    let old = if w(2) != 0 {
        let size = memory.read_bytes_at(w(2) + 2, 2).map_or(8, |b| u16::from_le_bytes([b[0], b[1]]) as usize);
        let bytes = memory.read_bytes_at(w(2), size.max(8)).unwrap_or_default();
        acl::parse(&bytes)?
    } else {
        Vec::new()
    };
    let bytes = acl::build(&acl::set_entries(&old, &entries)?);
    let block = crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &crate::kernel::pe::ImportName::ByName("LocalAlloc".into()), &[0, bytes.len() as u32], 0)
        .map_or(0, |o| o.value);
    if block == 0 {
        return Err(8); // ERROR_NOT_ENOUGH_MEMORY
    }
    let _ = memory.write_bytes(block, &bytes);
    Ok(block)
}
