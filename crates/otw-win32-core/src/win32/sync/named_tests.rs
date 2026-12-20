//! Tests of named and shared objects: namespaces, security and abandoned mutexes.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::run_tests::Flat;
use super::thread_tests::{alice, two_processes};
use super::alone_tests::alone_with;

// ── Named and duplicated objects: one per name for every process (#290, #291) ──

/// Process `ctx`'s thread `thread` calls `name` with `args`; `text`
/// (UTF-16) is at 0x100. Its result (DuplicateHandle: the handle it
/// wrote at 0x200), with the thread's last error.
pub(super) fn call_with(ctx: &ApiContext, thread: u32, name: &str, args: &[u32], text: &str) -> (u32, u32) {
    let mut memory = Flat(vec![0; 0x400], thread, 0);
    let wide: Vec<u8> = text.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
    memory.write_bytes(0x100, &wide).unwrap();
    ctx.shared.borrow_mut().last_error = 0;
    let value = match dispatch(ctx, &mut memory, name, args) {
        Some(outcome) => outcome.value,
        None => {
            let wide_args: Vec<u64> = args.iter().map(|&a| a as u64).collect();
            let outcome = crate::win32::ipc::call(ctx, &mut memory, name, &wide_args).expect(name);
            outcome.wide.unwrap_or(outcome.value as u64) as u32
        }
    };
    if name == "DuplicateHandle" {
        return (memory.read_u32(0x200).unwrap(), ctx.shared.borrow().last_error);
    }
    (value, ctx.shared.borrow().last_error)
}

/// WaitForSingleObject(handle, 0) by `thread` of `ctx`.
pub(super) fn poll(ctx: &ApiContext, thread: u32, handle: u32) -> u32 {
    call_with(ctx, thread, "WaitForSingleObject", &[handle, 0], "").0
}

pub(super) const WAIT_ABANDONED: u32 = 0x80;

#[test]
fn a_named_event_is_one_object_for_every_process() {
    // #290: process B opening the name got an event of its own, which
    // A's SetEvent never set.
    let ((a, a_main), (b, b_main, _)) = two_processes(alice());
    let name = "otw-290-ready";
    let (ours, error) = call_with(&a, a_main, "CreateEventW", &[0, 0, 0, 0x100], name);
    assert!(ours != 0 && error == 0);
    let (theirs, error) = call_with(&b, b_main, "CreateEventW", &[0, 1, 1, 0x100], name);
    assert_ne!(theirs, 0);
    assert_eq!(error, ERROR_ALREADY_EXISTS, "the second CreateEvent of the name");
    // (As the first made it: auto-reset, not set.)
    assert_eq!(poll(&b, b_main, theirs), WAIT_TIMEOUT);
    let (opened, _) = call_with(&b, b_main, "OpenEventW", &[0x1F_0003, 0, 0x100], &format!("Local\\{name}"));
    assert_ne!(opened, 0, "Local\\ is the session's namespace, as no prefix");
    call_with(&a, a_main, "SetEvent", &[ours], "");
    assert_eq!(poll(&b, b_main, opened), WAIT_OBJECT_0);
    assert_eq!(poll(&b, b_main, theirs), WAIT_TIMEOUT, "auto-reset: the wait in B took it");
    // A lone thread of A waits for B to set it, and is woken.
    let setter = b.shared.clone();
    let mut memory = alone_with(a_main, std::time::Duration::from_millis(50), move || {
        let b = ApiContext { shared: setter.clone(), ..ApiContext::default() };
        call_with(&b, b_main, "SetEvent", &[theirs], "");
    });
    let start = std::time::Instant::now();
    let outcome = wait(&a, &mut memory, Wait { handles: vec![ours], ..Wait::default() }, INFINITE);
    assert!(matches!(outcome, Outcome::Signaled(0)));
    assert!(start.elapsed() >= std::time::Duration::from_millis(50) && start.elapsed() < std::time::Duration::from_secs(5));
}

#[test]
fn object_names_are_case_sensitive_with_global_a_namespace_of_its_own() {
    let ((a, a_main), (b, b_main, _)) = two_processes(alice());
    let name = "otw-290-Names";
    let (event, _) = call_with(&a, a_main, "CreateEventW", &[0, 1, 0, 0x100], name);
    assert_ne!(event, 0);
    for other in ["OTW-290-NAMES", "Global\\otw-290-Names"] {
        assert_eq!(call_with(&b, b_main, "OpenEventW", &[0x1F_0003, 0, 0x100], other), (0, 2), "{other}");
    }
    // (The prefix itself in any case.)
    assert_ne!(call_with(&b, b_main, "OpenEventW", &[0x1F_0003, 0, 0x100], &format!("LOCAL\\{name}")).0, 0);
    let (global, error) = call_with(&b, b_main, "CreateEventW", &[0, 1, 0, 0x100], &format!("Global\\{name}"));
    assert!(global != 0 && error == 0, "a new object in the global namespace");
    assert_ne!(call_with(&a, a_main, "OpenEventW", &[0x1F_0003, 0, 0x100], &format!("global\\{name}")).0, 0);
}

#[test]
fn an_app_containers_names_are_in_a_namespace_of_its_own() {
    // #396: a process in an AppContainer (Firefox's media-engine CDM)
    // makes its objects named with no prefix or with `Local\` in its
    // package's directory, not in the session's; its broker reaches
    // them by the full name GetAppContainerNamedObjectPath gives.
    use crate::win32::security::token::AppContainer;
    let ((user, user_main), (_, _, _)) = two_processes(alice());
    let package = crate::win32::security::sid::app_container("fx.sb.cdm.otw-396");
    let lowbox = alice().lowbox(AppContainer { package: package.clone(), capabilities: Vec::new(), lpac: true });
    let ((cdm, cdm_main), (other_cdm, other_main, _)) = two_processes(lowbox);
    let name = "otw-396-ready";
    let (session, _) = call_with(&user, user_main, "CreateEventW", &[0, 1, 0, 0x100], name);
    assert_ne!(session, 0);
    // Not the session's object: a new one, in the AppContainer's.
    for spelled in [name.to_string(), format!("Local\\{name}")] {
        assert_eq!(call_with(&cdm, cdm_main, "OpenEventW", &[0x1F_0003, 0, 0x100], &spelled), (0, 2), "{spelled}");
    }
    let (own, error) = call_with(&cdm, cdm_main, "CreateEventW", &[0, 1, 0, 0x100], &format!("Local\\{name}"));
    assert!(own != 0 && error == 0, "a new object in the AppContainer's namespace");
    // Another process of the same package shares it.
    assert_ne!(call_with(&other_cdm, other_main, "OpenEventW", &[0x1F_0003, 0, 0x100], name).0, 0);
    // The broker, by its full name (the SID in any case).
    let full = format!("AppContainerNamedObjects\\{}\\{name}", package.to_string().to_lowercase());
    let (broker_view, error) = call_with(&user, user_main, "CreateEventW", &[0, 1, 0, 0x100], &full);
    assert!(broker_view != 0 && error == ERROR_ALREADY_EXISTS, "the broker opens the AppContainer's object");
    // Global names stay global for everyone; what the session's
    // process made there grants the AppContainer nothing (#421): the
    // name is found, access is denied.
    let (global, _) = call_with(&user, user_main, "CreateEventW", &[0, 1, 0, 0x100], "Global\\otw-396-global");
    assert_ne!(global, 0);
    assert_eq!(call_with(&cdm, cdm_main, "OpenEventW", &[0x1F_0003, 0, 0x100], "Global\\otw-396-global"), (0, 5));
    assert_eq!(call_with(&cdm, cdm_main, "OpenEventW", &[0x1F_0003, 0, 0x100], "Global\\otw-396-none"), (0, 2));
    // A mutex and a section of the same kind of name, likewise.
    let (mutex, _) = call_with(&cdm, cdm_main, "CreateMutexW", &[0, 0, 0x100], "otw-396-lock");
    assert_ne!(mutex, 0);
    assert_eq!(call_with(&user, user_main, "OpenMutexW", &[0x1F_0001, 0, 0x100], "otw-396-lock"), (0, 2));
}

/// `name` (CreateX/OpenX) by `thread` of `ctx` with SECURITY_ATTRIBUTES
/// at 0x200 whose descriptor's DACL is `aces` (None: no attributes).
fn call_secured(ctx: &ApiContext, thread: u32, name: &str, args: &[u32], text: &str, aces: Option<&[crate::win32::security::acl::Ace]>) -> (u32, u32) {
    let mut memory = Flat(vec![0; 0x400], thread, 0);
    let wide: Vec<u8> = text.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
    memory.write_bytes(0x100, &wide).unwrap();
    if let Some(aces) = aces {
        let acl = crate::win32::security::acl::build(aces);
        let descriptor = crate::win32::security::descriptor::self_relative(None, None, Some(&acl));
        memory.write_bytes(0x200, &[12, 0, 0, 0, 0x40, 0x02, 0, 0, 0, 0, 0, 0]).unwrap();
        memory.write_bytes(0x240, &descriptor).unwrap();
    }
    ctx.shared.borrow_mut().last_error = 0;
    let value = dispatch(ctx, &mut memory, name, args).expect(name).value;
    (value, ctx.shared.borrow().last_error)
}

#[test]
fn an_app_container_opens_the_sessions_objects_its_package_is_granted() {
    // #421: Windows' second check for an AppContainer's token: an
    // object outside its own directory must grant its package, one of
    // its capabilities or its ALL APPLICATION PACKAGES group the
    // rights asked for, as a broker's SECURITY_ATTRIBUTES or
    // SetSecurityInfo do, or as its own package's process made it.
    // #449: and its user and groups too (the first pass), and its
    // `Global\` names are its directory's own Global, shadowing the
    // global one for opening.
    use crate::win32::security::{acl::{Ace, ACCESS_ALLOWED}, token::AppContainer};
    let ((broker, broker_main), (_, _, _)) = two_processes(alice());
    let package = crate::win32::security::sid::app_container("fx.sb.cdm.otw-421");
    let lowbox = alice().lowbox(AppContainer { package: package.clone(), capabilities: Vec::new(), lpac: true });
    let ((cdm, cdm_main), (other_cdm, other_main, _)) = two_processes(lowbox);
    let stranger = alice().lowbox(AppContainer { package: crate::win32::security::sid::app_container("otw-421-stranger"), capabilities: Vec::new(), lpac: true });
    let ((stranger, stranger_main), _) = two_processes(stranger);
    // Everyone, and SYNCHRONIZE | EVENT_MODIFY_STATE for the package.
    let everyone_sid = crate::win32::security::Sid::parse(crate::win32::security::sid::EVERYONE).unwrap();
    let granted = [Ace::new(ACCESS_ALLOWED, 0, 0x1000_0000, everyone_sid.clone()), Ace::new(ACCESS_ALLOWED, 0, 0x10_0002, package.clone())];
    let (event, error) = call_secured(&broker, broker_main, "CreateEventW", &[0x200, 1, 0, 0x100], "Global\\otw-421-ready", Some(&granted));
    assert!(event != 0 && error == 0);
    assert_ne!(call_secured(&cdm, cdm_main, "OpenEventW", &[0x10_0002, 0, 0x100], "Global\\otw-421-ready", None).0, 0);
    assert_eq!(call_secured(&cdm, cdm_main, "OpenEventW", &[0x1F_0003, 0, 0x100], "Global\\otw-421-ready", None), (0, 5), "EVENT_ALL_ACCESS");
    assert_eq!(call_secured(&stranger, stranger_main, "OpenEventW", &[0x10_0000, 0, 0x100], "Global\\otw-421-ready", None), (0, 5), "another package");
    // CreateEvent makes one in its own Global, beside the global one.
    let (own_ready, error) = call_secured(&cdm, cdm_main, "CreateEventW", &[0, 1, 0, 0x100], "Global\\otw-421-ready", None);
    assert!(own_ready != 0 && error == 0, "a new one");
    assert_ne!(call_secured(&cdm, cdm_main, "OpenEventW", &[0x1F_0003, 0, 0x100], "Global\\otw-421-ready", None).0, 0, "its own, first");
    // A grant to the package alone fails the first pass.
    let package_only = [Ace::new(ACCESS_ALLOWED, 0, 0x10_0002, package.clone())];
    assert_ne!(call_secured(&broker, broker_main, "CreateEventW", &[0x200, 1, 0, 0x100], "Global\\otw-421-package", Some(&package_only)).0, 0);
    assert_eq!(call_secured(&stranger, stranger_main, "OpenEventW", &[0x10_0000, 0, 0x100], "Global\\otw-421-package", None), (0, 5));
    assert_eq!(call_secured(&other_cdm, other_main, "OpenEventW", &[0x10_0000, 0, 0x100], "Global\\otw-421-package", None), (0, 5), "no grant to its user");
    // GENERIC_ALL for ALL RESTRICTED APPLICATION PACKAGES: every LPAC.
    let everyone = [
        Ace::new(ACCESS_ALLOWED, 0, 0x1000_0000, everyone_sid.clone()),
        Ace::new(ACCESS_ALLOWED, 0, 0x1000_0000, crate::win32::security::Sid::parse(crate::win32::security::sid::ALL_RESTRICTED_APP_PACKAGES).unwrap()),
    ];
    let (mutex, _) = call_secured(&broker, broker_main, "CreateMutexW", &[0x200, 0, 0x100], "Global\\otw-421-lock", Some(&everyone));
    assert_ne!(mutex, 0);
    assert_ne!(call_secured(&stranger, stranger_main, "OpenMutexW", &[0x1F_0001, 0, 0x100], "Global\\otw-421-lock", None).0, 0);
    // What a process of the package makes in its Global is its
    // package's: another package's process does not find it.
    let (own, _) = call_secured(&cdm, cdm_main, "CreateSemaphoreW", &[0, 1, 1, 0x100], "Global\\otw-421-own", None);
    assert_ne!(own, 0);
    assert_ne!(call_secured(&other_cdm, other_main, "OpenSemaphoreW", &[0x1F_0003, 0, 0x100], "Global\\otw-421-own", None).0, 0);
    assert_eq!(call_secured(&stranger, stranger_main, "OpenSemaphoreW", &[0x10_0000, 0, 0x100], "Global\\otw-421-own", None), (0, 2));
    // A grant given afterwards, on the handle (SetSecurityInfo).
    let (later, _) = call_with(&broker, broker_main, "CreateEventW", &[0, 1, 0, 0x100], "Global\\otw-421-later");
    assert_eq!(call_secured(&cdm, cdm_main, "OpenEventW", &[0x10_0000, 0, 0x100], "Global\\otw-421-later", None), (0, 5));
    let mut memory = Flat(vec![0; 0x400], broker_main, 0);
    memory.write_bytes(0x300, &crate::win32::security::acl::build(&[Ace::new(ACCESS_ALLOWED, 0, 0x10_0000, everyone_sid.clone()), Ace::new(ACCESS_ALLOWED, 0, 0x10_0000, package.clone())])).unwrap();
    // (handle, SE_KERNEL_OBJECT, DACL_SECURITY_INFORMATION, .., DACL, ..)
    let set = crate::win32::security::api::dispatch(&broker, &mut memory, "SetSecurityInfo", &[later, 6, 4, 0, 0, 0x300, 0]).unwrap().value;
    assert_eq!(set, 0, "ERROR_SUCCESS");
    assert_ne!(call_secured(&cdm, cdm_main, "OpenEventW", &[0x10_0000, 0, 0x100], "Global\\otw-421-later", None).0, 0);
}

/// Alice, an administrator, elevated or not (the two halves of her
/// split token).
fn admin_alice(elevated: bool) -> crate::win32::security::Token {
    use crate::win32::security::{Sid, Token};
    Token::user("Alice", Sid::parse("S-1-5-21-7-8-9-1000").unwrap(), true, "C:\\Users\\Alice", elevated)
}

/// `name` by `thread` of `ctx` with SECURITY_ATTRIBUTES at 0x200 whose
/// descriptor (at 0x240, self-relative) has the DACL `dacl` (None: no
/// DACL present) and a SACL with the mandatory label `label` (RID,
/// policy), if any. CreateFileMapping goes to `ipc`.
fn call_labelled(ctx: &ApiContext, thread: u32, name: &str, args: &[u32], text: &str, dacl: Option<&[crate::win32::security::acl::Ace]>, label: Option<(u32, u32)>) -> (u32, u32) {
    use crate::win32::security::{acl, Sid};
    let mut memory = Flat(vec![0; 0x400], thread, 0);
    let wide: Vec<u8> = text.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
    memory.write_bytes(0x100, &wide).unwrap();
    let mut control: u16 = 0x8000; // SE_SELF_RELATIVE
    let mut body = Vec::new();
    let (mut sacl_at, mut dacl_at) = (0u32, 0u32);
    if let Some((rid, policy)) = label {
        control |= 0x10; // SE_SACL_PRESENT
        let mut ace_body = policy.to_le_bytes().to_vec();
        ace_body.extend_from_slice(&Sid::new(16, &[rid]).to_bytes());
        let ace = acl::Ace { kind: 0x11, flags: 0, mask: 0, sid: None, body: ace_body };
        sacl_at = 20 + body.len() as u32;
        body.extend_from_slice(&acl::build(&[ace]));
    }
    if let Some(aces) = dacl {
        control |= 0x4; // SE_DACL_PRESENT
        dacl_at = 20 + body.len() as u32;
        body.extend_from_slice(&acl::build(aces));
    }
    let mut descriptor = vec![1, 0];
    descriptor.extend_from_slice(&control.to_le_bytes());
    for offset in [0u32, 0, sacl_at, dacl_at] {
        descriptor.extend_from_slice(&offset.to_le_bytes());
    }
    descriptor.extend_from_slice(&body);
    memory.write_bytes(0x200, &[12, 0, 0, 0, 0x40, 0x02, 0, 0, 0, 0, 0, 0]).unwrap();
    memory.write_bytes(0x240, &descriptor).unwrap();
    ctx.shared.borrow_mut().last_error = 0;
    let value = match dispatch(ctx, &mut memory, name, args) {
        Some(outcome) => outcome.value,
        None => {
            let wide_args: Vec<u64> = args.iter().map(|&a| a as u64).collect();
            let outcome = crate::win32::ipc::call(ctx, &mut memory, name, &wide_args).expect(name);
            outcome.wide.unwrap_or(outcome.value as u64) as u32
        }
    };
    (value, ctx.shared.borrow().last_error)
}

// CreateFileMappingW(INVALID_HANDLE_VALUE, attributes, PAGE_READWRITE, 0, 4096, name).
const PAGEFILE: u32 = u32::MAX;

#[test]
fn the_users_unelevated_processes_open_what_the_elevated_ones_made_in_the_session() {
    // #438, as real Windows does it (scripts/windows-oracle/namedsec.c):
    // what is made with no descriptor in the session's namespace takes
    // what its BaseNamedObjects directory hands down, SYSTEM, the
    // creator's owner and the session's logon SID, all access. A UAC
    // split token's two halves share the logon session: the
    // unelevated copy opens and "creates" the elevated copy's objects
    // fully (NotepadNext's SingleApplication hands its file over).
    let ((high, high_main), _) = two_processes(admin_alice(true));
    let ((medium, medium_main), _) = two_processes(admin_alice(false));
    for (create, open, all, name) in [
        ("CreateEventW", "OpenEventW", 0x1F_0003, "otw-438-event"),
        ("CreateMutexW", "OpenMutexW", 0x1F_0001, "otw-438-mutex"),
        ("CreateSemaphoreW", "OpenSemaphoreW", 0x1F_0003, "otw-438-semaphore"),
    ] {
        let args: &[u32] = match create {
            "CreateEventW" => &[0, 1, 0, 0x100],
            "CreateMutexW" => &[0, 0, 0x100],
            _ => &[0, 0, 1, 0x100],
        };
        let (made, error) = call_with(&high, high_main, create, args, name);
        assert!(made != 0 && error == 0, "{name}");
        assert_ne!(call_with(&medium, medium_main, open, &[all, 0, 0x100], name).0, 0, "{name}: all access");
        let (again, error) = call_with(&medium, medium_main, create, args, name);
        assert!(again != 0 && error == ERROR_ALREADY_EXISTS, "{name}: Create opens it");
    }
    let (section, error) = call_with(&high, high_main, "CreateFileMappingW", &[PAGEFILE, 0, 4, 0, 4096, 0x100], "otw-438-section");
    assert!(section != 0 && error == 0);
    assert_ne!(call_with(&medium, medium_main, "OpenFileMappingW", &[0xF_001F, 0, 0x100], "otw-438-section").0, 0, "FILE_MAP_ALL_ACCESS");
    let (again, error) = call_with(&medium, medium_main, "CreateFileMappingW", &[PAGEFILE, 0, 4, 0, 4096, 0x100], "otw-438-section");
    assert!(again != 0 && error == ERROR_ALREADY_EXISTS);
    // An administrator elevated over the shoulder (another account, a
    // logon of its own) does not hold the session's logon SID: what the
    // user made is closed to it; what it made is open to the user.
    let mut other = crate::win32::security::Token::user("Admin", crate::win32::security::Sid::parse("S-1-5-21-7-8-9-500").unwrap(), true, "C:\\Users\\Admin", true);
    other.separate_logon = true;
    let ((other, other_main), _) = two_processes(other);
    let ((user, user_main), _) = two_processes(alice());
    assert_ne!(call_with(&user, user_main, "CreateEventW", &[0, 1, 0, 0x100], "otw-438-users").0, 0);
    assert_eq!(call_with(&other, other_main, "OpenEventW", &[0x10_0000, 0, 0x100], "otw-438-users"), (0, 5));
    assert_eq!(call_with(&other, other_main, "CreateEventW", &[0, 1, 0, 0x100], "otw-438-users"), (0, 5));
    assert_ne!(call_with(&other, other_main, "CreateEventW", &[0, 1, 0, 0x100], "otw-438-admins").0, 0);
    assert_ne!(call_with(&user, user_main, "OpenEventW", &[0x1F_0003, 0, 0x100], "otw-438-admins").0, 0);
}

/// The tokens Chromium's sandbox (Firefox's) makes from `user`'s:
/// USER_LIMITED (every group but Users, Everyone, Interactive and the
/// logon SID deny-only; Users, Everyone, RESTRICTED and, if
/// `logon`, the logon SID TokenLogonSid gives restricting) at Low,
/// USER_LOCKDOWN (all deny-only, the NULL SID restricting) at Low,
/// and USER_RESTRICTED_SAME_ACCESS (all its SIDs restricting) at Low.
fn sandbox_tokens(user: &crate::win32::security::Token, logon: bool) -> [crate::win32::security::Token; 3] {
    use crate::win32::security::{sid, token, Sid};
    let parse = |text: &str| Sid::parse(text).unwrap();
    let logon_sid = user.logon_sid();
    let groups: Vec<Sid> = user.groups().into_iter().map(|(sid, _)| sid).filter(|sid| sid.authority != 16).collect();
    let keep = [parse(sid::USERS), parse(sid::EVERYONE), parse(sid::INTERACTIVE), logon_sid.clone()];
    let deny: Vec<Sid> = groups.iter().filter(|sid| !keep.contains(sid)).cloned().collect();
    let mut restricting = vec![parse(sid::USERS), parse(sid::EVERYONE), parse(sid::RESTRICTED)];
    if logon {
        restricting.push(logon_sid.clone());
    }
    let mut limited = user.restricted(&deny, true, &restricting);
    assert!(limited.set_integrity(token::LOW));
    let mut all_denied: Vec<Sid> = groups.iter().filter(|sid| **sid != logon_sid).cloned().collect();
    all_denied.push(user.user.sid.clone());
    let mut lockdown = user.restricted(&all_denied, true, &[parse(sid::NULL)]);
    assert!(lockdown.set_integrity(token::LOW));
    let mut everything = groups.clone();
    everything.push(user.user.sid.clone());
    let mut same = user.restricted(&[], false, &everything);
    assert!(same.set_integrity(token::LOW));
    [limited, lockdown, same]
}

#[test]
fn a_sandboxs_tokens_are_held_to_named_objects_and_their_implicit_medium_label() {
    // #441, as the windows-latest runner showed (namedsec.c): a
    // restricted token is checked a second time with its restricting
    // SIDs; the session's objects grant the logon SID, which Chromium
    // adds to them from TokenLogonSid. Below Medium, no writing to an
    // object with no label (Medium); a Low process's objects are Low.
    let user = alice();
    let ((parent, parent_main), _) = two_processes(user.clone());
    assert_ne!(call_with(&parent, parent_main, "CreateEventW", &[0, 1, 0, 0x100], "otw-441-parents").0, 0);
    let [limited, lockdown, same] = sandbox_tokens(&user, true);
    let ((child, child_main), (sibling, sibling_main, _)) = two_processes(limited);
    assert_ne!(call_with(&child, child_main, "OpenEventW", &[0x10_0000, 0, 0x100], "otw-441-parents").0, 0, "SYNCHRONIZE");
    assert_eq!(call_with(&child, child_main, "OpenEventW", &[0x2, 0, 0x100], "otw-441-parents"), (0, 5), "EVENT_MODIFY_STATE: no write up");
    assert_eq!(call_with(&child, child_main, "CreateEventW", &[0, 1, 0, 0x100], "otw-441-parents"), (0, 5), "all access");
    // What it makes is Low: its sibling (Low too) sets it, the parent too.
    assert_ne!(call_with(&child, child_main, "CreateEventW", &[0, 1, 0, 0x100], "otw-441-childs").0, 0);
    assert_ne!(call_with(&sibling, sibling_main, "OpenEventW", &[0x1F_0003, 0, 0x100], "otw-441-childs").0, 0);
    assert_ne!(call_with(&parent, parent_main, "OpenEventW", &[0x1F_0003, 0, 0x100], "otw-441-childs").0, 0);
    // Without the logon SID among its restricting SIDs: nothing of the
    // session's, and it makes nothing there (it may in Global\).
    let [no_logon, ..] = sandbox_tokens(&user, false);
    let ((blind, blind_main), _) = two_processes(no_logon);
    assert_eq!(call_with(&blind, blind_main, "OpenEventW", &[0x10_0000, 0, 0x100], "otw-441-parents"), (0, 5));
    assert_eq!(call_with(&blind, blind_main, "CreateEventW", &[0, 1, 0, 0x100], "otw-441-blind"), (0, 5));
    assert_ne!(call_with(&blind, blind_main, "CreateEventW", &[0, 1, 0, 0x100], "Global\\otw-441-blind").0, 0);
    // A lockdown token: nothing anywhere, unless its thread runs on
    // the sandbox's initial token (impersonating it) for now.
    let ((locked, locked_main), _) = two_processes(lockdown);
    assert_eq!(call_with(&locked, locked_main, "OpenEventW", &[0x10_0000, 0, 0x100], "otw-441-parents"), (0, 5));
    assert_eq!(call_with(&locked, locked_main, "CreateEventW", &[0, 1, 0, 0x100], "Global\\otw-441-locked"), (0, 5));
    assert_eq!(call_with(&locked, locked_main, "CreateFileMappingW", &[PAGEFILE, 0, 4, 0, 4096, 0x100], "otw-441-locked"), (0, 5));
    let pid = locked.shared.borrow().pid;
    locked.shared.borrow_mut().current_thread = locked_main;
    crate::win32::security::handles::set_thread_token(pid, locked_main, Some(same));
    assert_ne!(call_with(&locked, locked_main, "OpenEventW", &[0x10_0000, 0, 0x100], "otw-441-parents").0, 0, "the initial token");
    crate::win32::security::handles::set_thread_token(pid, locked_main, None);
    assert_eq!(call_with(&locked, locked_main, "OpenEventW", &[0x10_0000, 0, 0x100], "otw-441-parents"), (0, 5), "lowered");
}

#[test]
fn a_pipe_made_with_no_descriptor_lets_others_only_read() {
    // #442, as the windows-latest runner showed (namedsec.c): a named
    // pipe made with no descriptor grants SYSTEM, Administrators and
    // its creator's owner all access, Everyone and ANONYMOUS LOGON
    // reading. An unelevated client of an elevated server may open it
    // for reading only, and may not make another instance of it; a
    // descriptor the server gives (Qt's QLocalServer::WorldAccessOption)
    // is what holds instead. A Low process's pipe is Low.
    use crate::win32::security::acl::{Ace, ACCESS_ALLOWED};
    use crate::win32::security::Sid;
    const FAILED: u32 = u32::MAX;
    let ((high, high_main), _) = two_processes(admin_alice(true));
    let ((medium, medium_main), _) = two_processes(admin_alice(false));
    let pipe = "\\\\.\\pipe\\otw-442-elevated";
    // CreateNamedPipeW(name, PIPE_ACCESS_DUPLEX, byte, unlimited, ...).
    let make = [0x100, 3, 0, 255, 4096, 4096, 0, 0];
    let open = |access: u32| [0x100, access, 0, 0, 3, 0, 0];
    for _ in 0..3 {
        assert_ne!(call_with(&high, high_main, "CreateNamedPipeW", &make, pipe).0, FAILED);
    }
    assert_eq!(call_with(&medium, medium_main, "CreateFileW", &open(0xC000_0000), pipe), (FAILED, 5), "GENERIC_READ|GENERIC_WRITE");
    assert_eq!(call_with(&medium, medium_main, "CreateFileW", &open(0x4000_0000), pipe), (FAILED, 5), "GENERIC_WRITE");
    assert_eq!(call_with(&medium, medium_main, "CreateFileW", &open(0x3), pipe), (FAILED, 5), "FILE_READ_DATA|FILE_WRITE_DATA");
    assert_ne!(call_with(&medium, medium_main, "CreateFileW", &open(0x8000_0000), pipe).0, FAILED, "GENERIC_READ");
    assert_eq!(call_with(&medium, medium_main, "CreateNamedPipeW", &make, pipe), (FAILED, 5), "another instance");
    assert_ne!(call_with(&high, high_main, "CreateFileW", &open(0xC000_0000), pipe).0, FAILED);
    // The unelevated side's pipe: the elevated side (an administrator)
    // opens it fully.
    assert_ne!(call_with(&medium, medium_main, "CreateNamedPipeW", &make, "\\\\.\\pipe\\otw-442-unelevated").0, FAILED);
    assert_ne!(call_with(&high, high_main, "CreateFileW", &open(0xC000_0000), "\\\\.\\pipe\\otw-442-unelevated").0, FAILED);
    // A descriptor for Everyone: the unelevated side writes too.
    let everyone = [Ace::new(ACCESS_ALLOWED, 0, 0x1000_0000, Sid::parse("S-1-1-0").unwrap())];
    let world = "\\\\.\\pipe\\otw-442-world";
    let made = call_labelled(&high, high_main, "CreateNamedPipeW", &[0x100, 3, 0, 255, 4096, 4096, 0, 0x200], world, Some(&everyone), None);
    assert_ne!(made.0, FAILED);
    assert_ne!(call_with(&medium, medium_main, "CreateFileW", &open(0xC000_0000), world).0, FAILED);
    // A Low process: it reads the world's pipe, writes it not (no
    // label: Medium); its own pipe is Low, so another Low one writes.
    let mut low = alice();
    assert!(low.set_integrity(crate::win32::security::token::LOW));
    let ((low, low_main), (other_low, other_low_main, _)) = two_processes(low);
    assert_ne!(call_with(&high, high_main, "CreateNamedPipeW", &make, world).0, FAILED);
    assert_eq!(call_with(&low, low_main, "CreateFileW", &open(0xC000_0000), world), (FAILED, 5));
    assert_ne!(call_with(&low, low_main, "CreateFileW", &open(0x8000_0000), world).0, FAILED);
    assert_ne!(call_with(&low, low_main, "CreateNamedPipeW", &make, "\\\\.\\pipe\\otw-442-low").0, FAILED);
    assert_ne!(call_with(&other_low, other_low_main, "CreateFileW", &open(0xC000_0000), "\\\\.\\pipe\\otw-442-low").0, FAILED);
    // A sandbox's lockdown token makes no pipe.
    let [_, lockdown, _] = sandbox_tokens(&alice(), true);
    let ((locked, locked_main), _) = two_processes(lockdown);
    assert_eq!(call_with(&locked, locked_main, "CreateNamedPipeW", &make, "\\\\.\\pipe\\otw-442-locked"), (FAILED, 5));
}

#[test]
fn an_app_container_meets_pipes_as_windows_holds_it() {
    // #447, as the windows-latest runner showed (namedsec.c
    // `appcontainer`): an AppContainer process opens a pipe only when
    // its DACL grants its user or groups and also its package, a
    // capability of its or ALL APPLICATION PACKAGES (an LPAC one: ALL
    // RESTRICTED APPLICATION PACKAGES); a pipe made with no descriptor
    // grants none of them. It makes no pipe of a new plain name; its
    // `LOCAL\` names are in its own directory, which others name in
    // full (`\\.\pipe\Sessions\<n>\AppContainerNamedObjects\<SID>\`).
    use crate::win32::security::acl::{Ace, ACCESS_ALLOWED};
    use crate::win32::security::{sid, token::AppContainer, Sid};
    const FAILED: u32 = u32::MAX;
    let ((broker, broker_main), _) = two_processes(admin_alice(false));
    let package = sid::app_container("fx.sb.cdm.otw-447");
    let boxed = |lpac: bool| admin_alice(false).lowbox(AppContainer { package: package.clone(), capabilities: Vec::new(), lpac });
    let ((cdm, cdm_main), (other_cdm, other_main, _)) = two_processes(boxed(false));
    let ((lpac, lpac_main), _) = two_processes(boxed(true));
    let make = [0x100, 3, 0, 255, 4096, 4096, 0, 0];
    let open = |access: u32| [0x100, access, 0, 0, 3, 0, 0];
    // The broker's pipe with no descriptor: refused, even for reading.
    let plain = "\\\\.\\pipe\\otw-447-broker";
    for _ in 0..2 {
        assert_ne!(call_with(&broker, broker_main, "CreateNamedPipeW", &make, plain).0, FAILED);
    }
    assert_eq!(call_with(&cdm, cdm_main, "CreateFileW", &open(0x8000_0000), plain), (FAILED, 5));
    assert_eq!(call_with(&cdm, cdm_main, "CreateNamedPipeW", &make, plain), (FAILED, 5), "another instance");
    // One for Everyone and ALL APPLICATION PACKAGES, with no label:
    // read and written (an unlabelled pipe is not Medium to it); the
    // LPAC one is not of that group.
    let everyone = Sid::parse(sid::EVERYONE).unwrap();
    let granted = [Ace::new(ACCESS_ALLOWED, 0, 0x1000_0000, everyone.clone()), Ace::new(ACCESS_ALLOWED, 0, 0x1000_0000, Sid::parse(sid::ALL_APP_PACKAGES).unwrap())];
    let shared = "\\\\.\\pipe\\otw-447-shared";
    for _ in 0..3 {
        assert_ne!(call_labelled(&broker, broker_main, "CreateNamedPipeW", &[0x100, 3, 0, 255, 4096, 4096, 0, 0x200], shared, Some(&granted), None).0, FAILED);
    }
    assert_ne!(call_with(&cdm, cdm_main, "CreateFileW", &open(0xC000_0000), shared).0, FAILED);
    assert_eq!(call_with(&lpac, lpac_main, "CreateFileW", &open(0x8000_0000), shared), (FAILED, 5));
    // A NULL DACL grants it nothing.
    let null = "\\\\.\\pipe\\otw-447-null";
    assert_ne!(call_labelled(&broker, broker_main, "CreateNamedPipeW", &[0x100, 3, 0, 255, 4096, 4096, 0, 0x200], null, None, Some((0x1000, 1))).0, FAILED);
    assert_eq!(call_with(&cdm, cdm_main, "CreateFileW", &open(0x8000_0000), null), (FAILED, 5));
    // Its own pipes: not of a new plain name; `LOCAL\` in its
    // directory, open to it and to another process of its package.
    assert_eq!(call_with(&cdm, cdm_main, "CreateNamedPipeW", &make, "\\\\.\\pipe\\otw-447-mine"), (FAILED, 5));
    let local = "\\\\.\\pipe\\LOCAL\\otw-447-mine";
    for _ in 0..4 {
        assert_ne!(call_with(&cdm, cdm_main, "CreateNamedPipeW", &make, local).0, FAILED);
    }
    assert_ne!(call_with(&cdm, cdm_main, "CreateFileW", &open(0xC000_0000), local).0, FAILED);
    assert_ne!(call_with(&other_cdm, other_main, "CreateFileW", &open(0xC000_0000), local).0, FAILED);
    // The broker: `LOCAL\` is part of its name (not found); the full
    // name finds it, and it is the owner.
    assert_eq!(call_with(&broker, broker_main, "CreateFileW", &open(0xC000_0000), local), (FAILED, 2));
    assert_eq!(call_with(&broker, broker_main, "CreateFileW", &open(0xC000_0000), "\\\\.\\pipe\\otw-447-mine"), (FAILED, 2));
    let full = format!("\\\\.\\pipe\\Sessions\\1\\AppContainerNamedObjects\\{package}\\otw-447-mine");
    assert_ne!(call_with(&broker, broker_main, "CreateFileW", &open(0xC000_0000), &full).0, FAILED);
}

#[test]
fn in_global_an_elevated_processs_objects_let_the_unelevated_ones_only_read_and_wait() {
    // #438: `\BaseNamedObjects` hands nothing down, so an object made
    // there with no descriptor takes the creator's default DACL: an
    // elevated administrator's grants Administrators and SYSTEM all,
    // the logon SID GENERIC_READ|GENERIC_EXECUTE. The unelevated half
    // holds Administrators deny-only: it may wait and query, not set,
    // and CreateX (all access) is refused (ERROR_ACCESS_DENIED).
    let ((high, high_main), _) = two_processes(admin_alice(true));
    let ((medium, medium_main), _) = two_processes(admin_alice(false));
    assert_ne!(call_with(&high, high_main, "CreateEventW", &[0, 1, 0, 0x100], "Global\\otw-438-event").0, 0);
    assert_ne!(call_with(&medium, medium_main, "OpenEventW", &[0x10_0000, 0, 0x100], "Global\\otw-438-event").0, 0, "SYNCHRONIZE");
    assert_ne!(call_with(&medium, medium_main, "OpenEventW", &[0x8000_0000, 0, 0x100], "Global\\otw-438-event").0, 0, "GENERIC_READ");
    assert_eq!(call_with(&medium, medium_main, "OpenEventW", &[0x2, 0, 0x100], "Global\\otw-438-event"), (0, 5), "EVENT_MODIFY_STATE");
    assert_eq!(call_with(&medium, medium_main, "OpenEventW", &[0x1F_0003, 0, 0x100], "Global\\otw-438-event"), (0, 5));
    assert_eq!(call_with(&medium, medium_main, "CreateEventW", &[0, 1, 0, 0x100], "Global\\otw-438-event"), (0, 5));
    // A mutex's MUTEX_MODIFY_STATE is its query bit: granted.
    assert_ne!(call_with(&high, high_main, "CreateMutexW", &[0, 0, 0x100], "Global\\otw-438-mutex").0, 0);
    assert_ne!(call_with(&medium, medium_main, "OpenMutexW", &[0x10_0001, 0, 0x100], "Global\\otw-438-mutex").0, 0);
    assert_eq!(call_with(&medium, medium_main, "OpenMutexW", &[0x1F_0001, 0, 0x100], "Global\\otw-438-mutex"), (0, 5));
    // What the unelevated half made there grants its user: the elevated
    // half, the same user, opens it fully.
    assert_ne!(call_with(&medium, medium_main, "CreateSemaphoreW", &[0, 0, 1, 0x100], "Global\\otw-438-semaphore").0, 0);
    assert_ne!(call_with(&high, high_main, "OpenSemaphoreW", &[0x1F_0003, 0, 0x100], "Global\\otw-438-semaphore").0, 0);
    // Sections: making one in Global\ takes SeCreateGlobalPrivilege,
    // which the unelevated half lacks; the elevated one's may be mapped
    // for reading only.
    assert_eq!(call_with(&medium, medium_main, "CreateFileMappingW", &[PAGEFILE, 0, 4, 0, 4096, 0x100], "Global\\otw-438-mine"), (0, 5));
    assert_ne!(call_with(&high, high_main, "CreateFileMappingW", &[PAGEFILE, 0, 4, 0, 4096, 0x100], "Global\\otw-438-section").0, 0);
    assert_ne!(call_with(&medium, medium_main, "OpenFileMappingW", &[0x4, 0, 0x100], "Global\\otw-438-section").0, 0, "FILE_MAP_READ");
    assert_eq!(call_with(&medium, medium_main, "OpenFileMappingW", &[0x2, 0, 0x100], "Global\\otw-438-section"), (0, 5), "FILE_MAP_WRITE");
    assert_eq!(call_with(&medium, medium_main, "CreateFileMappingW", &[PAGEFILE, 0, 4, 0, 4096, 0x100], "Global\\otw-438-section"), (0, 5));
}

#[test]
fn a_descriptor_given_at_creation_decides_and_its_label_takes_writing_up() {
    // #438: an explicit DACL is the object's, for every opener; a
    // descriptor with a label and no DACL keeps the default DACL; a
    // High label with no-write-up lets a Medium process wait, not
    // modify (no-read-up: not map for reading either).
    use crate::win32::security::{acl::{Ace, ACCESS_ALLOWED}, Sid};
    let ((high, high_main), _) = two_processes(admin_alice(true));
    let ((medium, medium_main), _) = two_processes(admin_alice(false));
    let everyone = [Ace::new(ACCESS_ALLOWED, 0, 0x1000_0000, Sid::parse("S-1-1-0").unwrap())];
    let made = |name: &str, dacl: Option<&[Ace]>, label: Option<(u32, u32)>| {
        let (handle, error) = call_labelled(&high, high_main, "CreateEventW", &[0x200, 1, 0, 0x100], name, dacl, label);
        assert!(handle != 0 && error == 0, "{name}");
    };
    made("Global\\otw-438-everyone", Some(&everyone), None);
    assert_ne!(call_with(&medium, medium_main, "OpenEventW", &[0x1F_0003, 0, 0x100], "Global\\otw-438-everyone").0, 0);
    made("Global\\otw-438-high", Some(&everyone), Some((0x3000, 1)));
    assert_ne!(call_with(&medium, medium_main, "OpenEventW", &[0x10_0000, 0, 0x100], "Global\\otw-438-high").0, 0, "SYNCHRONIZE");
    assert_eq!(call_with(&medium, medium_main, "OpenEventW", &[0x2, 0, 0x100], "Global\\otw-438-high"), (0, 5), "no write up");
    assert_ne!(call_with(&high, high_main, "OpenEventW", &[0x1F_0003, 0, 0x100], "Global\\otw-438-high").0, 0, "not above the elevated one");
    // A label only: the default DACL stays (the session's: open).
    made("otw-438-label-only", None, Some((0x1000, 1)));
    assert_ne!(call_with(&medium, medium_main, "OpenEventW", &[0x1F_0003, 0, 0x100], "otw-438-label-only").0, 0);
    // A DACL granting SYSTEM only: closed to both halves.
    made("otw-438-system", Some(&[Ace::new(ACCESS_ALLOWED, 0, 0x1000_0000, Sid::parse("S-1-5-18").unwrap())]), None);
    assert_eq!(call_with(&medium, medium_main, "OpenEventW", &[0x10_0000, 0, 0x100], "otw-438-system"), (0, 5));
    assert_eq!(call_with(&high, high_main, "OpenEventW", &[0x10_0000, 0, 0x100], "otw-438-system"), (0, 5));
    // A descriptor with no DACL present: the default, not a NULL DACL
    // (in Global\, the medium half may only wait).
    let (bare, _) = call_labelled(&high, high_main, "CreateMutexW", &[0x200, 0, 0x100], "Global\\otw-438-bare", None, None);
    assert_ne!(bare, 0);
    assert_eq!(call_with(&medium, medium_main, "OpenMutexW", &[0x1F_0001, 0, 0x100], "Global\\otw-438-bare"), (0, 5));
    // No-read-up on a section: FILE_MAP_READ refused.
    let (section, _) = call_labelled(&high, high_main, "CreateFileMappingW", &[PAGEFILE, 0x200, 4, 0, 4096, 0x100], "otw-438-nr", Some(&everyone), Some((0x3000, 3)));
    assert_ne!(section, 0);
    assert_eq!(call_with(&medium, medium_main, "OpenFileMappingW", &[0x4, 0, 0x100], "otw-438-nr"), (0, 5));
    assert_ne!(call_with(&high, high_main, "OpenFileMappingW", &[0x4, 0, 0x100], "otw-438-nr").0, 0);
}

#[test]
fn a_name_another_kind_of_object_has_gives_invalid_handle() {
    let ((a, a_main), (b, b_main, _)) = two_processes(alice());
    let name = "otw-290-kinds";
    assert_ne!(call_with(&a, a_main, "CreateEventW", &[0, 1, 0, 0x100], name).0, 0);
    assert_eq!(call_with(&b, b_main, "CreateMutexW", &[0, 0, 0x100], name), (0, 6));
    assert_eq!(call_with(&b, b_main, "CreateSemaphoreW", &[0, 1, 1, 0x100], name), (0, 6));
    assert_eq!(call_with(&b, b_main, "OpenMutexW", &[0x1F_0001, 0, 0x100], name), (0, 6));
    assert_eq!(call_with(&b, b_main, "OpenSemaphoreW", &[0x1F_0003, 0, 0x100], name), (0, 6));
    assert_eq!(call_with(&b, b_main, "OpenEventW", &[0x1F_0003, 0, 0x100], "otw-290-nothing"), (0, 2));
}

#[test]
fn a_named_mutex_guards_a_single_instance_across_processes() {
    // "Is the program already running?": the second instance's
    // CreateMutex of the name says it exists, and does not own it.
    let ((a, a_main), (b, b_main, _)) = two_processes(alice());
    let name = "otw-290-single-instance";
    let (first, error) = call_with(&a, a_main, "CreateMutexW", &[0, 1, 0x100], name);
    assert!(first != 0 && error == 0);
    let (second, error) = call_with(&b, b_main, "CreateMutexW", &[0, 1, 0x100], name);
    assert!(second != 0 && error == ERROR_ALREADY_EXISTS);
    assert_eq!(poll(&b, b_main, second), WAIT_TIMEOUT, "A owns it");
    assert_eq!(call_with(&b, b_main, "ReleaseMutex", &[second], ""), (0, 288), "not B's to release");
    assert_eq!(poll(&a, a_main, first), WAIT_OBJECT_0, "A takes it again (recursively)");
    call_with(&a, a_main, "ReleaseMutex", &[first], "");
    assert_eq!(poll(&b, b_main, second), WAIT_TIMEOUT, "A still holds it once");
    call_with(&a, a_main, "ReleaseMutex", &[first], "");
    assert_eq!(poll(&b, b_main, second), WAIT_OBJECT_0, "free: now B's");
    assert_eq!(poll(&a, a_main, first), WAIT_TIMEOUT);
    assert_eq!(call_with(&b, b_main, "ReleaseMutex", &[second], "").0, 1);
    // It lives while a process has a handle to it; then the name is
    // free, and the next instance is the first again.
    let (third, _) = call_with(&b, b_main, "OpenMutexW", &[0x1F_0001, 0, 0x100], name);
    assert_ne!(third, 0);
    for (ctx, thread, handle) in [(&a, a_main, first), (&b, b_main, second)] {
        call_with(ctx, thread, "CloseHandle", &[handle], "");
    }
    assert_eq!(call_with(&a, a_main, "CreateMutexW", &[0, 1, 0x100], name).1, ERROR_ALREADY_EXISTS, "B still has a handle");
    call_with(&b, b_main, "CloseHandle", &[third], "");
    crate::win32::kobj::with(|k| k.close_all(a.shared.borrow().pid));
    assert_eq!(call_with(&b, b_main, "CreateMutexW", &[0, 1, 0x100], name).1, 0, "a new one");
}

#[test]
fn a_shared_mutex_its_owners_process_ends_holding_is_abandoned() {
    let ((a, a_main), (b, _, _)) = two_processes(alice());
    let name = "otw-290-abandoned-by-process";
    let (ours, _) = call_with(&a, a_main, "CreateMutexW", &[0, 1, 0x100], name);
    let (theirs, _) = call_with(&b, b_main_of(&b), "OpenMutexW", &[0x1F_0001, 0, 0x100], name);
    assert!(ours != 0 && theirs != 0);
    let a_pid = a.shared.borrow().pid;
    // B's lone thread waits for good; A ends holding it.
    let mut memory = alone_with(b_main_of(&b), std::time::Duration::from_millis(50), move || {
        crate::win32::kobj::with(|k| k.close_all(a_pid));
    });
    let outcome = wait(&b, &mut memory, Wait { handles: vec![theirs], ..Wait::default() }, INFINITE);
    assert!(matches!(outcome, Outcome::Abandoned(0)), "WAIT_ABANDONED_0");
    // The waiting thread owns it now, plainly.
    assert_eq!(poll(&b, memory.current_thread(), theirs), WAIT_OBJECT_0);
}

pub(super) fn b_main_of(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow().main_thread
}

#[test]
fn a_shared_mutex_its_owning_thread_ends_holding_is_abandoned_once() {
    let ((a, a_main), (b, b_main, b_worker)) = two_processes(alice());
    let name = "otw-290-abandoned-by-thread";
    let (theirs, _) = call_with(&b, b_worker, "CreateMutexW", &[0, 1, 0x100], name);
    let (ours, _) = call_with(&a, a_main, "OpenMutexW", &[0x1F_0001, 0, 0x100], name);
    assert_eq!(poll(&a, a_main, ours), WAIT_TIMEOUT);
    assert_eq!(poll(&b, b_main, theirs), WAIT_TIMEOUT, "the worker's, not any thread's of its process");
    thread_exited(&b, b_worker, 0);
    assert_eq!(poll(&a, a_main, ours), WAIT_ABANDONED);
    call_with(&a, a_main, "ReleaseMutex", &[ours], "");
    assert_eq!(poll(&b, b_main, theirs), WAIT_OBJECT_0, "told only once");
}

#[test]
fn a_mutex_its_owning_thread_ends_holding_is_abandoned_in_its_own_process_too() {
    let (_, (b, b_main, b_worker)) = two_processes(alice());
    let (mutex, _) = call_with(&b, b_worker, "CreateMutexW", &[0, 1, 0], "");
    assert!(b.shared.borrow().sync.objects.contains_key(&mutex), "an unnamed mutex stays the process's own");
    thread_exited(&b, b_worker, 0);
    assert_eq!(poll(&b, b_main, mutex), WAIT_ABANDONED);
    assert_eq!(poll(&b, b_main, mutex), WAIT_OBJECT_0);
}

#[test]
fn a_wait_on_all_with_an_abandoned_mutex_among_them_says_which() {
    let ((a, a_main), (b, _, b_worker)) = two_processes(alice());
    let (event, _) = call_with(&a, a_main, "CreateEventW", &[0, 1, 1, 0x100], "otw-290-all-event");
    let (mutex, _) = call_with(&b, b_worker, "CreateMutexW", &[0, 1, 0x100], "otw-290-all-mutex");
    let (theirs, _) = call_with(&a, a_main, "OpenMutexW", &[0x1F_0001, 0, 0x100], "otw-290-all-mutex");
    assert!(event != 0 && mutex != 0 && theirs != 0);
    thread_exited(&b, b_worker, 0);
    let mut memory = Flat(vec![0; 0x400], a_main, 0);
    for (i, h) in [event, theirs].iter().enumerate() {
        memory.write_u32(0x300 + 8 * i as u32, *h).unwrap();
    }
    assert_eq!(dispatch(&a, &mut memory, "WaitForMultipleObjects", &[2, 0x300, 1, 0]).unwrap().value, WAIT_ABANDONED + 1);
}

#[test]
fn a_mutex_given_to_another_process_signals_there_when_released() {
    // #291: DuplicateHandle of a mutex gave the other process an
    // event nothing ever set (a sandbox broker's "alive" mutex).
    let ((a, a_main), (b, b_main, _)) = two_processes(alice());
    let b_pid = b.shared.borrow().pid;
    let (mutex, _) = call_with(&a, a_main, "CreateMutexW", &[0, 1, 0], "");
    let process = open_process(&a, b_pid);
    let (theirs, _) = call_with(&a, a_main, "DuplicateHandle", &[u32::MAX, mutex, process, 0x200, 0, 0, 2], "");
    assert_ne!(theirs, 0);
    assert_eq!(object_kind(&a, mutex), Some(ObjectKind::Mutex));
    assert_eq!(poll(&b, b_main, theirs), WAIT_TIMEOUT, "A owns it");
    let releaser = a.shared.clone();
    let mut memory = alone_with(b_main, std::time::Duration::from_millis(50), move || {
        let a = ApiContext { shared: releaser.clone(), ..ApiContext::default() };
        call_with(&a, a_main, "ReleaseMutex", &[mutex], "");
    });
    let start = std::time::Instant::now();
    let outcome = wait(&b, &mut memory, Wait { handles: vec![theirs], ..Wait::default() }, INFINITE);
    assert!(matches!(outcome, Outcome::Signaled(0)), "{outcome:?} after {:?}", start.elapsed());
    assert!(start.elapsed() >= std::time::Duration::from_millis(50), "it succeeded at once, owned by A");
    assert_eq!(poll(&a, a_main, mutex), WAIT_TIMEOUT, "B's now");
}

#[test]
fn a_mutex_given_to_another_process_is_abandoned_there_when_its_owner_ends() {
    let ((a, a_main), (b, _, _)) = two_processes(alice());
    let (a_pid, b_pid) = (a.shared.borrow().pid, b.shared.borrow().pid);
    let (alive, _) = call_with(&a, a_main, "CreateMutexW", &[0, 1, 0], "");
    let process = open_process(&a, b_pid);
    let (theirs, _) = call_with(&a, a_main, "DuplicateHandle", &[u32::MAX, alive, process, 0x200, 0, 0, 2], "");
    assert_ne!(theirs, 0);
    let mut memory = alone_with(b_main_of(&b), std::time::Duration::from_millis(50), move || {
        crate::win32::kobj::with(|k| k.close_all(a_pid));
    });
    let outcome = wait(&b, &mut memory, Wait { handles: vec![theirs], ..Wait::default() }, INFINITE);
    assert!(matches!(outcome, Outcome::Abandoned(0)));
}

#[test]
fn a_semaphore_given_to_another_process_counts_the_same_in_both() {
    // #291: DuplicateHandle of a semaphore failed ("not shareable").
    let ((a, a_main), (b, b_main, _)) = two_processes(alice());
    let b_pid = b.shared.borrow().pid;
    let (semaphore, _) = call_with(&a, a_main, "CreateSemaphoreW", &[0, 0, 2, 0], "");
    let process = open_process(&a, b_pid);
    let (theirs, error) = call_with(&a, a_main, "DuplicateHandle", &[u32::MAX, semaphore, process, 0x200, 0, 0, 2], "");
    assert!(theirs != 0 && error == 0);
    let mut memory = Flat(vec![0; 0x400], b_main, 0);
    assert_eq!(dispatch(&b, &mut memory, "ReleaseSemaphore", &[theirs, 2, 0x300]).unwrap().value, 1);
    assert_eq!(memory.read_u32(0x300), Some(0), "its count before");
    assert_eq!(call_with(&b, b_main, "ReleaseSemaphore", &[theirs, 1, 0], ""), (0, 298), "past its maximum");
    assert_eq!(poll(&a, a_main, semaphore), WAIT_OBJECT_0);
    assert_eq!(poll(&b, b_main, theirs), WAIT_OBJECT_0);
    assert_eq!(poll(&a, a_main, semaphore), WAIT_TIMEOUT, "both counts taken, one in each process");
}

#[test]
fn unnamed_objects_stay_the_processs_own() {
    // Waits on them take no lock but the process's (VLC waits on its
    // own thousands of times a second).
    let ctx = ApiContext::default();
    let mut memory = Flat(vec![0; 0x400], 1, 0);
    for (name, args) in [("CreateEventW", vec![0, 0, 0, 0]), ("CreateMutexW", vec![0, 0, 0]), ("CreateSemaphoreW", vec![0, 0, 1, 0])] {
        let handle = dispatch(&ctx, &mut memory, name, &args).unwrap().value;
        assert!(ctx.shared.borrow().sync.objects.contains_key(&handle) && !ctx.shared.borrow().sync.shared.contains_key(&handle), "{name}");
    }
}
