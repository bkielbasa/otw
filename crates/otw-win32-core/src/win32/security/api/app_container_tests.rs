//! Tests of AppContainers: their SIDs, profiles, capabilities and lowbox tokens.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::*;

#[test]
fn a_broker_grants_its_app_container_a_folder_and_a_key() {
    // #421: GrantAppContainerAccess as Chromium's sandbox does it: the
    // object's DACL (GetNamedSecurityInfo), an entry for the package's
    // SID merged in (SetEntriesInAcl), set back (SetNamedSecurityInfo).
    // The AppContainer's process then reads there; GetNamedSecurityInfo
    // gives the list back.
    use super::super::access::{self, Decision, FileOp, RegOp};
    use super::super::token::AppContainer;
    let drive = crate::win32::crt::TestDir::drive("broker-grant-452");
    std::fs::create_dir_all(drive.join("Otw421Api/Cdm")).unwrap();
    std::fs::write(drive.join("Otw421Api/Cdm/manifest.json"), b"{}").unwrap();
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().token = alice(false);
    let package = sid::app_container("fx.sb.cdm.otw421api");
    let cdm = alice(false).lowbox(AppContainer { package: package.clone(), capabilities: Vec::new(), lpac: true });
    let mut m = Sparse::default();
    let call = |m: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, m, name, args).unwrap().value;
    let folder = "C:\\Otw421Api\\Cdm";
    let file = format!("{folder}\\manifest.json");
    assert_eq!(access::file(&cdm, FileOp::Read, &file, &|_| false), Decision::Deny);
    wide_at(&mut m, 0x3000, folder);
    assert_eq!(call(&mut m, "GetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 4, 0, 0, 0x1000, 0, 0x1004]), 0);
    let old = m.read_u32(0x1000).unwrap();
    // EXPLICIT_ACCESS: GENERIC_READ|GENERIC_EXECUTE, GRANT_ACCESS,
    // SUB_CONTAINERS_AND_OBJECTS_INHERIT, a trustee by SID.
    m.write_bytes(0x5000, &package.to_bytes()).unwrap();
    for (at, value) in [(0x2000, 0xA000_0000), (0x2004, 1), (0x2008, 3)] {
        m.write_u32(at, value).unwrap();
    }
    call(&mut m, "BuildTrusteeWithSidW", &[0x200C, 0x5000]);
    assert_eq!(call(&mut m, "SetEntriesInAclW", &[1, 0x2000, old, 0x1008]), 0);
    let acl = m.read_u32(0x1008).unwrap();
    assert_eq!(call(&mut m, "SetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 4, 0, 0, acl, 0]), 0);
    assert_eq!(access::file(&cdm, FileOp::Read, &file, &|_| false), Decision::Allow);
    assert_eq!(access::file(&cdm, FileOp::Write, &file, &|_| false), Decision::Deny);
    // Given back as set.
    assert_eq!(call(&mut m, "GetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 4, 0, 0, 0x1000, 0, 0x1004]), 0);
    let given = m.read_u32(0x1000).unwrap();
    let aces = super::super::acl::parse(&read_acl(&mut m, given).unwrap()).unwrap();
    // Its own entry (generic rights made the file's), then what C:\
    // hands down to a folder (#452).
    assert_eq!((aces[0].mask, aces[0].flags, aces[0].sid.clone()), (0x0012_00A9, 3, Some(package.clone())));
    assert!(aces.len() > 1 && aces[1..].iter().all(|e| e.flags & super::super::acl::INHERITED != 0), "{aces:?}");
    // Set again, protected and empty: nothing for the package.
    m.write_bytes(0x6000, &super::super::acl::build(&[])).unwrap();
    assert_eq!(call(&mut m, "SetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 0x8000_0004, 0, 0, 0x6000, 0]), 0);
    assert_eq!(access::file(&cdm, FileOp::Read, &file, &|_| false), Decision::Deny);
    // SetFileSecurity, from a descriptor: the file itself (with the
    // folder protected and empty, the file's own entries are all
    // there is: its user's too, #449).
    let everyone = Sid::parse(sid::EVERYONE).unwrap();
    let descriptor = descriptor::self_relative(
        None,
        None,
        Some(&super::super::acl::build(&[super::super::acl::Ace::new(0, 0, 0x8000_0000, everyone), super::super::acl::Ace::new(0, 0, 0x8000_0000, package.clone())])),
    );
    m.write_bytes(0x7000, &descriptor).unwrap();
    wide_at(&mut m, 0x3400, &file);
    // Under a protected, empty DACL only the file's owner may change
    // its DACL (#530): Alice made it.
    assert_eq!(call(&mut m, "SetFileSecurityW", &[0x3400, 4, 0x7000]), 0, "not known to be hers");
    assert_eq!(ctx.shared.borrow().last_error, 5);
    super::super::object_acl::set_owner(super::super::object_acl::file(&file).unwrap(), alice(false).user.sid.clone());
    assert_eq!(call(&mut m, "SetFileSecurityW", &[0x3400, 4, 0x7000]), 1);
    assert_eq!(access::file(&cdm, FileOp::Read, &file, &|_| false), Decision::Allow);
    // Information without the DACL, or a bad ACL.
    m.write_bytes(0x6100, &[9, 0, 8, 0, 0, 0, 0, 0]).unwrap();
    assert_eq!(call(&mut m, "SetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 2, 0, 0, 0x6100, 0]), 0);
    assert_eq!(call(&mut m, "SetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 4, 0, 0, 0x6100, 0]), INVALID_ACL);

    // A key of the user's, by SetNamedSecurityInfo's name for it.
    wide_at(&mut m, 0x3800, "CURRENT_USER\\Software\\Otw421Api");
    let key = |path: &str| path.split('\\').map(String::from).collect::<Vec<_>>();
    let below = key("HKEY_USERS\\S-1-5-21-7-8-9-1000\\Software\\Otw421Api\\Cdm");
    assert_eq!(access::registry(&cdm, RegOp::Read, &below), Decision::Deny);
    let key_acl = super::super::acl::build(&[super::super::acl::Ace::new(0, 2, 0x2_0019, package.clone())]);
    m.write_bytes(0x6200, &key_acl).unwrap();
    assert_eq!(call(&mut m, "SetNamedSecurityInfoW", &[0x3800, SE_REGISTRY_KEY, 4, 0, 0, 0x6200, 0]), 0);
    assert_eq!(access::registry(&cdm, RegOp::Read, &below), Decision::Allow);
    for object in [super::super::object_acl::file(folder).unwrap(), super::super::object_acl::file(&file).unwrap(), super::super::object_acl::key(&below[..4])] {
        super::super::object_acl::forget(&object);
    }
}

#[test]
fn app_container_sids_are_derived_from_their_names() {
    // #76: Firefox's broker derives its media-engine CDM's AppContainer
    // SID from its name; Chromium's sandbox registers it with
    // KERNELBASE's AppContainerRegisterSid (a missing export is a
    // CHECK failure) and looks its moniker up again.
    let ctx = ApiContext::default();
    let mut m = Sparse::default();
    let call = |m: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, m, name, args).unwrap().value;
    wide_at(&mut m, 0x3000, "fx.sb.cdm.Test");
    assert_eq!(call(&mut m, "DeriveAppContainerSidFromAppContainerName", &[0x3000, 0x1000]), 0);
    let package = m.read_u32(0x1000).unwrap();
    assert_eq!(sid_at(&mut m, package), sid::app_container("fx.sb.cdm.Test"));
    assert_eq!(sid_at(&mut m, package), sid::app_container("FX.SB.CDM.TEST"), "case does not matter");
    assert_eq!(call(&mut m, "DeriveAppContainerSidFromAppContainerName", &[0x3000, 0]), E_INVALIDARG);
    // Registered, its moniker found again.
    wide_at(&mut m, 0x3400, "fx.sb.cdm.Test");
    assert_eq!(call(&mut m, "AppContainerRegisterSid", &[package, 0x3400, 0x3400]), 0);
    assert_eq!(call(&mut m, "AppContainerLookupMoniker", &[package, 0x1100]), 0);
    let moniker = m.read_u32(0x1100).unwrap();
    assert_eq!(String::from_utf16_lossy(&unicode::read_wstr(&mut m, moniker)), "fx.sb.cdm.Test");
    assert_eq!(call(&mut m, "AppContainerFreeMemory", &[moniker]), 1);
    assert_eq!(call(&mut m, "AppContainerUnregisterSid", &[package]), 0);
    assert_eq!(call(&mut m, "AppContainerLookupMoniker", &[package, 0x1100]), 0x8007_0490, "ERROR_NOT_FOUND");
    // CreateAppContainerProfile: made once, then "already exists".
    wide_at(&mut m, 0x3800, "otw.test.profile");
    assert_eq!(call(&mut m, "CreateAppContainerProfile", &[0x3800, 0x3800, 0x3800, 0, 0, 0x1200]), 0);
    assert_eq!({ let at = m.read_u32(0x1200).unwrap(); sid_at(&mut m, at) }, sid::app_container("otw.test.profile"));
    assert_eq!(call(&mut m, "CreateAppContainerProfile", &[0x3800, 0x3800, 0x3800, 0, 0, 0x1200]), 0x8007_00B7);
    assert_eq!(call(&mut m, "DeleteAppContainerProfile", &[0x3800]), 0);
    assert_eq!(call(&mut m, "CreateAppContainerProfile", &[0x3800, 0x3800, 0x3800, 0, 0, 0x1200]), 0);
    call(&mut m, "DeleteAppContainerProfile", &[0x3800]);
}

#[test]
fn an_app_container_profile_has_its_folders() {
    // #396: what Firefox's broker registers for its CDM gets the
    // folders Windows makes, in the caller's profile; the AC folder is
    // what GetAppContainerFolderPath gives; DeleteAppContainerProfile
    // removes them.
    let drive = crate::win32::crt::TestDir::drive("app-container-profile");
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().token = alice(false);
    let mut m = Sparse::default();
    let call = |m: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, m, name, args).unwrap().value;
    let moniker = "fx.sb.cdm.otw396";
    let folder = drive.join("Users/Alice/AppData/Local/Packages").join(moniker);
    // AppContainerRegisterSid (Chromium's way).
    let package = sid::app_container(moniker);
    m.write_bytes(0x2000, &package.to_bytes()).unwrap();
    wide_at(&mut m, 0x3000, moniker);
    assert_eq!(call(&mut m, "AppContainerRegisterSid", &[0x2000, 0x3000, 0x3000]), 0);
    for sub in ["AC/Temp", "AC/INetCache", "LocalState", "TempState"] {
        assert!(folder.join(sub).is_dir(), "{sub}");
    }
    // GetAppContainerFolderPath(SID as text, &path).
    wide_at(&mut m, 0x3400, &package.to_string());
    assert_eq!(call(&mut m, "GetAppContainerFolderPath", &[0x3400, 0x1000]), 0);
    let path = { let at = m.read_u32(0x1000).unwrap(); String::from_utf16_lossy(&unicode::read_wstr(&mut m, at)) };
    assert_eq!(path, format!("C:\\Users\\Alice\\AppData\\Local\\Packages\\{moniker}\\AC"));
    call(&mut m, "AppContainerUnregisterSid", &[0x2000]);
    assert_eq!(call(&mut m, "GetAppContainerFolderPath", &[0x3400, 0x1000]), 0x8007_0490, "not registered");
    assert_eq!(call(&mut m, "GetAppContainerFolderPath", &[0x3400, 0]), E_INVALIDARG);
    let _ = std::fs::remove_dir_all(&folder);
    // CreateAppContainerProfile, then DeleteAppContainerProfile.
    assert_eq!(call(&mut m, "CreateAppContainerProfile", &[0x3000, 0x3000, 0x3000, 0, 0, 0x1200]), 0);
    assert!(folder.join("AC/Temp").is_dir());
    assert_eq!(call(&mut m, "DeleteAppContainerProfile", &[0x3000]), 0);
    assert!(!folder.exists());
}

#[test]
fn an_app_containers_named_object_path_is_its_directory() {
    // #396: GetAppContainerNamedObjectPath(token, SID, length, buffer,
    // &length): the directory the AppContainer's `Local\` names are
    // in, for the given SID or the token's AppContainer.
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().token = alice(false);
    ctx.shared.borrow_mut().needs_nt = true;
    let mut m = Sparse::default();
    let call = |m: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, m, name, args).unwrap().value;
    let package = sid::app_container("fx.sb.cdm.otw396");
    let expected = format!("AppContainerNamedObjects\\{package}");
    m.write_bytes(0x2000, &package.to_bytes()).unwrap();
    // Too small: the length it needs (with the terminator).
    assert_eq!(call(&mut m, "GetAppContainerNamedObjectPath", &[0, 0x2000, 4, 0x3000, 0x1000]), 0);
    assert_eq!(ctx.shared.borrow().last_error, INSUFFICIENT_BUFFER);
    assert_eq!(m.read_u32(0x1000), Some(expected.len() as u32 + 1));
    assert_eq!(call(&mut m, "GetAppContainerNamedObjectPath", &[0, 0x2000, 0x100, 0x3000, 0x1000]), 1);
    assert_eq!(String::from_utf16_lossy(&unicode::read_wstr(&mut m, 0x3000)), expected);
    // No SID: the token's AppContainer's; none for a token in none.
    let lowbox = alice(false).lowbox(super::super::token::AppContainer { package: package.clone(), capabilities: Vec::new(), lpac: true });
    let handle = super::super::handles::new_handle(&ctx, lowbox).unwrap();
    assert_eq!(call(&mut m, "GetAppContainerNamedObjectPath", &[handle, 0, 0x100, 0x3800, 0x1000]), 1);
    assert_eq!(String::from_utf16_lossy(&unicode::read_wstr(&mut m, 0x3800)), expected);
    assert_eq!(call(&mut m, "GetAppContainerNamedObjectPath", &[0, 0, 0x100, 0x3800, 0x1000]), 0);
    assert_eq!(ctx.shared.borrow().last_error, INVALID_PARAMETER);
}

#[test]
fn a_named_capability_has_a_sid_and_a_group_sid() {
    let ctx = ApiContext::default();
    let mut m = Sparse::default();
    wide_at(&mut m, 0x3000, "lpacCom");
    // (name, &group SIDs, &count, &SIDs, &count)
    assert_eq!(dispatch(&ctx, &mut m, "DeriveCapabilitySidsFromName", &[0x3000, 0x1000, 0x1004, 0x1008, 0x100C]).unwrap().value, 1);
    assert_eq!((m.read_u32(0x1004), m.read_u32(0x100C)), (Some(1), Some(1)));
    let group = { let at = m.read_u32(0x1000).unwrap(); m.read_u32(at) }.unwrap();
    let capability = { let at = m.read_u32(0x1008).unwrap(); m.read_u32(at) }.unwrap();
    let (expected, expected_group) = sid::capability("lpacCom");
    assert_eq!(sid_at(&mut m, capability), expected);
    assert_eq!(sid_at(&mut m, group), expected_group);
    assert!(expected.to_string().starts_with("S-1-15-3-1024-"));
    assert!(expected_group.to_string().starts_with("S-1-5-32-"));
    assert_eq!(expected.sub.len(), 10);
    assert_eq!(sid::capability("LPACCOM"), sid::capability("lpacCom"));
}

#[test]
fn chromiums_capability_and_app_container_token_calls() {
    // What Firefox 161's broker calls on the way to its CDM's token
    // (#76): NTDLL's RtlDeriveCapabilitySidsFromName into its own
    // buffers, then KERNELBASE's CreateAppContainerToken, with the
    // NOALLAPPPKG capability for a less privileged AppContainer.
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().token = alice(false);
    ctx.shared.borrow_mut().needs_nt = true;
    let mut m = Sparse::default();
    let call = |m: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, m, name, args).unwrap().value;
    // UNICODE_STRING (4-byte pointers): length, maximum, buffer.
    wide_at(&mut m, 0x3000, "lpacCom");
    m.write_u32(0x2000, 14 | (16 << 16)).unwrap();
    m.write_u32(0x2004, 0x3000).unwrap();
    assert_eq!(call(&mut m, "RtlDeriveCapabilitySidsFromName", &[0x2000, 0x5000, 0x5100]), 0);
    let (capability, group) = sid::capability("lpacCom");
    assert_eq!((sid_at(&mut m, 0x5000), sid_at(&mut m, 0x5100)), (group, capability.clone()));
    // SECURITY_CAPABILITIES: package, capabilities, count, reserved.
    let package = sid::app_container("fx.sb.cdm.Test");
    let opt_out = sid::capability(LPAC_CAPABILITY).0;
    m.write_bytes(0x5200, &package.to_bytes()).unwrap();
    m.write_bytes(0x5300, &opt_out.to_bytes()).unwrap();
    for (i, at) in [0x5100u32, 0x5300].into_iter().enumerate() {
        m.write_u32(0x5400 + 8 * i as u32, at).unwrap();
        m.write_u32(0x5404 + 8 * i as u32, 4).unwrap();
    }
    m.write_u32(0x5500, 0x5200).unwrap();
    m.write_u32(0x5504, 0x5400).unwrap();
    m.write_u32(0x5508, 2).unwrap();
    assert_eq!(call(&mut m, "CreateAppContainerToken", &[0, 0x5500, 0x1000]), 1);
    let token = token_of(&ctx, m.read_u32(0x1000).unwrap()).unwrap();
    let app_container = token.limits.app_container.expect("an AppContainer's");
    assert_eq!((app_container.package, app_container.capabilities, app_container.lpac), (package, vec![capability], true));
}

#[test]
fn chromiums_app_container_functions_are_found() {
    // Chromium's sandbox binds these with GetProcAddress and CHECKs
    // each (a missing one stops Firefox's parent), then calls them
    // with the arguments counted here.
    use crate::kernel::pe::ImportName;
    let ctx = ApiContext::default();
    for (dll, name, count) in [
        ("KERNELBASE.dll", "AppContainerRegisterSid", 3),
        ("KERNELBASE.dll", "AppContainerUnregisterSid", 1),
        ("KERNELBASE.dll", "AppContainerLookupMoniker", 2),
        ("KERNELBASE.dll", "AppContainerFreeMemory", 1),
        ("KERNELBASE.dll", "CreateAppContainerToken", 3),
        ("KERNELBASE.dll", "GetAppContainerNamedObjectPath", 5),
        ("USERENV.dll", "GetAppContainerFolderPath", 2),
        ("KERNELBASE.dll", "DeriveCapabilitySidsFromName", 5),
        ("USERENV.dll", "DeriveAppContainerSidFromAppContainerName", 2),
        ("USERENV.dll", "CreateAppContainerProfile", 6),
        ("USERENV.dll", "DeleteAppContainerProfile", 1),
        ("ntdll.dll", "NtCreateLowBoxToken", 9),
        ("ntdll.dll", "RtlDeriveCapabilitySidsFromName", 3),
    ] {
        let import = ImportName::ByName(name.into());
        assert_eq!(crate::win32::arg_count(dll, &import), Some(count), "{dll}!{name}");
        assert_eq!(crate::win32::x64::arg_count(&ctx, dll, &import), Some(count), "{dll}!{name} (64-bit)");
    }
    for name in ["NtCreateLowBoxToken", "RtlDeriveCapabilitySidsFromName"] {
        assert!(crate::win32::nt::NTDLL_EXPORTS.contains(&name), "{name} in NTDLL's image");
    }
}

#[test]
fn a_lowbox_token_is_an_app_containers() {
    // NtCreateLowBoxToken: Chromium's AccessToken::CreateAppContainer
    // makes the CDM's token so; GetTokenInformation tells it from
    // others by TokenIsAppContainer and gives its package and
    // capabilities.
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().token = alice(false);
    ctx.shared.borrow_mut().needs_nt = true;
    let mut m = Sparse::default();
    let call = |m: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, m, name, args).unwrap().value;
    let package = sid::app_container("fx.sb.cdm.Test");
    let (capability, _) = sid::capability("lpacCom");
    m.write_bytes(0x3000, &package.to_bytes()).unwrap();
    m.write_bytes(0x3100, &capability.to_bytes()).unwrap();
    // One SID_AND_ATTRIBUTES (4-byte pointers): the capability, enabled.
    m.write_u32(0x3200, 0x3100).unwrap();
    m.write_u32(0x3204, 4).unwrap();
    let process = super::super::handles::CURRENT_PROCESS_TOKEN;
    assert_eq!(call(&mut m, "NtCreateLowBoxToken", &[0x1000, process, 0x02000000, 0, 0x3000, 1, 0x3200, 0, 0]), 0);
    let lowbox = m.read_u32(0x1000).unwrap();
    let token = token_of(&ctx, lowbox).unwrap();
    let app_container = token.limits.app_container.clone().expect("an AppContainer's");
    assert_eq!((app_container.package, app_container.capabilities), (package.clone(), vec![capability.clone()]));
    assert_eq!(token.integrity_rid(), super::super::token::LOW);
    // TokenIsAppContainer, TokenAppContainerSid, TokenCapabilities.
    assert_eq!(call(&mut m, "GetTokenInformation", &[lowbox, 29, 0x4000, 4, 0x4100]), 1);
    assert_eq!(m.read_u32(0x4000), Some(1));
    assert_eq!(call(&mut m, "GetTokenInformation", &[lowbox, 31, 0x4000, 0x100, 0x4100]), 1);
    assert_eq!({ let at = m.read_u32(0x4000).unwrap(); sid_at(&mut m, at) }, package);
    assert_eq!(call(&mut m, "GetTokenInformation", &[lowbox, 30, 0x4000, 0x100, 0x4100]), 1);
    assert_eq!(m.read_u32(0x4000), Some(1));
    assert_eq!({ let at = m.read_u32(0x4004).unwrap(); sid_at(&mut m, at) }, capability);
    // The user's own token is no AppContainer's.
    assert_eq!(call(&mut m, "GetTokenInformation", &[process, 29, 0x4000, 4, 0x4100]), 1);
    assert_eq!(m.read_u32(0x4000), Some(0));
    assert_eq!(call(&mut m, "GetTokenInformation", &[process, 31, 0x4000, 0x100, 0x4100]), 1);
    assert_eq!(m.read_u32(0x4000), Some(0));
}
