#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::ImportName;
use crate::win32::{nt6::testing::Sparse, ApiContext, GuestMemory};

/// A drive C: of the test's own (its registry with it).
struct Drive(std::path::PathBuf);

impl Drop for Drive {
    fn drop(&mut self) {
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn drive(tag: &str) -> Drive {
    let root = std::env::temp_dir().join(format!("otw-services-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("WINDOWS/SYSTEM")).unwrap();
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = Some(root.clone()));
    Drive(root)
}

fn alice(elevated: bool) -> Token {
    Token::user("Alice", Sid::new(5, &[21, 1, 2, 3, 1000]), true, "C:\\Users\\Alice", elevated)
}

fn bob() -> Token {
    Token::user("Bob", Sid::new(5, &[21, 1, 2, 3, 1001]), false, "C:\\Users\\Bob", false)
}

fn service(name: &str) -> Config {
    Config {
        name: name.into(),
        display_name: format!("{name} Service"),
        service_type: SERVICE_WIN32_OWN_PROCESS,
        start: SERVICE_DEMAND_START,
        error_control: 1,
        image_path: format!("\"C:\\Program Files\\{name}\\{name}.exe\""),
        ..Config::default()
    }
}

/// A process of its own with `token`, `ptr`-byte pointers.
fn process(token: Token, ptr: u32) -> (ApiContext, Sparse) {
    let ctx = ApiContext::default();
    let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.pid = pid;
        shared.token = token;
        shared.x64 = ptr == 8;
    }
    (ctx, Sparse::new(ptr))
}

fn call(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, m, "ADVAPI32.dll", &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name} is not handled")).value
}

fn error(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow().last_error
}

fn put_wide(m: &mut Sparse, at: u32, text: &str) -> u32 {
    let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    let _ = m.write_bytes(at, &bytes);
    at
}

fn read_wide(m: &mut Sparse, at: u32) -> String {
    String::from_utf16_lossy(&crate::win32::unicode::read_wstr(m, at))
}

#[test]
fn a_service_is_kept_in_the_registry_as_windows_keeps_it() {
    let _drive = drive("registry");
    let mut config = service("RegKept");
    config.dependencies = vec!["RpcSs".into(), "Tcpip".into()];
    config.description = String::new();
    create(&config).unwrap();
    let path = format!("{SERVICES}\\RegKept");
    let dword = |value: &str| crate::win32::registry::query(&path, value).map(|(kind, d)| (kind, u32::from_le_bytes(d[..4].try_into().unwrap())));
    assert_eq!(dword("Type"), Some((4, 0x10)));
    assert_eq!(dword("Start"), Some((4, 3)));
    assert_eq!(dword("ErrorControl"), Some((4, 1)));
    let (kind, image) = crate::win32::registry::query(&path, "ImagePath").unwrap();
    assert_eq!((kind, image.as_slice()), (2, b"\"C:\\Program Files\\RegKept\\RegKept.exe\"".as_slice()));
    assert_eq!(crate::win32::registry::query(&path, "ObjectName").unwrap().1, b"LocalSystem");
    assert_eq!(crate::win32::registry::query(&path, "DisplayName").unwrap().1, b"RegKept Service");
    assert_eq!(crate::win32::registry::query(&path, "DependOnService").unwrap(), (7, b"RpcSs\0Tcpip\0".to_vec()));
    // Its security descriptor, in Security\Security.
    let (kind, sd) = crate::win32::registry::query(&format!("{path}\\Security"), "Security").unwrap();
    assert_eq!(kind, 3);
    assert_eq!(sd, default_security());
    // Read back, by any case of its name.
    let read = config_of("regkept");
    assert_eq!(read.name, "RegKept");
    assert_eq!(read.dependencies, ["RpcSs", "Tcpip"]);
    assert_eq!(read.account, "LocalSystem");
    assert_eq!(status("RegKept"), Status { service_type: 0x10, state: SERVICE_STOPPED, win32_exit_code: 1077, ..Status::default() });
}

fn config_of(name: &str) -> Config {
    config(name).unwrap()
}

#[test]
fn creating_checks_names_as_windows_does() {
    let _drive = drive("names");
    create(&service("Dup")).unwrap();
    assert_eq!(create(&service("dup")), Err(ERROR_SERVICE_EXISTS));
    let mut other = service("Other");
    other.display_name = "DUP SERVICE".into();
    assert_eq!(create(&other), Err(ERROR_DUPLICATE_SERVICE_NAME));
    assert_eq!(create(&service("a\\b")), Err(ERROR_INVALID_NAME));
    let mut no_path = service("NoPath");
    no_path.image_path.clear();
    assert_eq!(create(&no_path), Err(ERROR_INVALID_PARAMETER));
    let mut bad_start = service("BadStart");
    bad_start.start = 7;
    assert_eq!(create(&bad_start), Err(ERROR_INVALID_PARAMETER));
    // The display name defaults to the name.
    let mut plain = service("Plain");
    plain.display_name.clear();
    create(&plain).unwrap();
    assert_eq!(config_of("Plain").display_name, "Plain");
    assert_eq!(key_name("Dup Service").as_deref(), Some("Dup"));
}

#[test]
fn changing_a_service_keeps_what_is_not_changed() {
    let _drive = drive("change");
    create(&service("Chg")).unwrap();
    change("Chg", &Change { start: Some(SERVICE_AUTO_START), image_path: Some("C:\\new.exe".into()), ..Change::default() }).unwrap();
    let config = config_of("Chg");
    assert_eq!((config.start, config.image_path.as_str(), config.display_name.as_str()), (SERVICE_AUTO_START, "C:\\new.exe", "Chg Service"));
    assert_eq!(change("Chg", &Change { start: Some(9), ..Change::default() }), Err(ERROR_INVALID_PARAMETER));
    assert_eq!(change("Nope", &Change::default()), Err(ERROR_SERVICE_DOES_NOT_EXIST));
    set_description("Chg", "Keeps things going.").unwrap();
    assert_eq!(config_of("Chg").description, "Keeps things going.");
    set_description("Chg", "").unwrap();
    assert!(crate::win32::registry::query(&format!("{SERVICES}\\Chg"), "Description").is_none());
}

#[test]
fn a_deleted_service_goes_once_no_handle_holds_it() {
    let _drive = drive("delete");
    create(&service("Del")).unwrap();
    let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
    add_handle(pid, 0x40, Open { target: Target::Service("Del".into()), access: SERVICE_ALL_ACCESS });
    add_handle(pid, 0x44, Open { target: Target::Service("Del".into()), access: SERVICE_QUERY_STATUS });
    delete("Del").unwrap();
    // Marked: still there, and not to be made again or started.
    assert!(marked_for_delete("Del"));
    assert_eq!(delete("Del"), Err(ERROR_SERVICE_MARKED_FOR_DELETE));
    assert_eq!(create(&service("Del")), Err(ERROR_SERVICE_MARKED_FOR_DELETE));
    assert_eq!(begin_start("Del", (pid, 1), &[]), Err(ERROR_SERVICE_MARKED_FOR_DELETE));
    assert!(close_handle(pid, 0x40));
    assert!(find("Del").is_some());
    // The last handle closes (here: its process ends).
    process_ended(pid);
    assert!(find("Del").is_none());
    assert!(!crate::win32::registry::key_exists(&format!("{SERVICES}\\Del")));
    assert!(!close_handle(pid, 0x44));
    // Made again afresh.
    create(&service("Del")).unwrap();
}

#[test]
fn who_may_do_what() {
    let _drive = drive("access");
    create(&service("Acl")).unwrap();
    // An elevated administrator: everything; unelevated, and a standard
    // user: connect and look only.
    assert_eq!(manager_access(&alice(true), SC_MANAGER_ALL_ACCESS), Ok(SC_MANAGER_ALL_ACCESS));
    assert_eq!(manager_access(&alice(false), SC_MANAGER_ALL_ACCESS), Err(ERROR_ACCESS_DENIED));
    assert_eq!(manager_access(&bob(), SC_MANAGER_CREATE_SERVICE), Err(ERROR_ACCESS_DENIED));
    assert!(manager_access(&bob(), SC_MANAGER_CONNECT | SC_MANAGER_ENUMERATE_SERVICE).is_ok());
    assert!(manager_access(&bob(), GENERIC_READ).is_ok());
    assert!(manager_access(&local_system(), SC_MANAGER_ALL_ACCESS).is_ok());
    assert_eq!(service_access("Acl", &alice(true), SERVICE_ALL_ACCESS), Ok(SERVICE_ALL_ACCESS));
    assert_eq!(service_access("Acl", &bob(), SERVICE_START), Err(ERROR_ACCESS_DENIED));
    assert!(service_access("Acl", &bob(), SERVICE_QUERY_STATUS | SERVICE_QUERY_CONFIG | SERVICE_INTERROGATE).is_ok());
    assert_eq!(service_access("Acl", &bob(), GENERIC_EXECUTE), Err(ERROR_ACCESS_DENIED));
    // LocalSystem may start and stop it, and, a member of Administrators
    // as on Windows, delete it.
    assert!(service_access("Acl", &local_system(), SERVICE_START | SERVICE_STOP).is_ok());
    assert!(service_access("Acl", &local_system(), DELETE).is_ok());
    // MAXIMUM_ALLOWED: all it grants.
    assert_eq!(service_access("Acl", &bob(), MAXIMUM_ALLOWED), Ok(0x2018D));
    // What Mozilla's maintenance service does: users may start and stop it.
    let users = Sid::parse(crate::win32::security::sid::USERS).unwrap();
    let mut aces = crate::win32::security::acl::parse(&dacl_of(&security("Acl")).unwrap()).unwrap();
    aces.push(crate::win32::security::acl::Ace::new(0, 0, SERVICE_START | SERVICE_STOP | SERVICE_QUERY_STATUS, users));
    let dacl = crate::win32::security::acl::build(&aces);
    set_security("Acl", &descriptor::self_relative(None, None, Some(&dacl)));
    assert!(service_access("Acl", &bob(), SERVICE_START | SERVICE_STOP).is_ok());
    // A denial before a grant wins.
    let denied = crate::win32::security::acl::build(&[
        crate::win32::security::acl::Ace::new(1, 0, SERVICE_START, Sid::parse(crate::win32::security::sid::EVERYONE).unwrap()),
        crate::win32::security::acl::Ace::new(0, 0, SERVICE_ALL_ACCESS, Sid::parse(crate::win32::security::sid::EVERYONE).unwrap()),
    ]);
    assert_eq!(access_check(Some(&denied), &bob(), SERVICE_START), Err(ERROR_ACCESS_DENIED));
    assert_eq!(access_check(Some(&denied), &bob(), SERVICE_STOP), Ok(SERVICE_STOP));
    // A NULL DACL: everyone, everything.
    assert_eq!(access_check(Some(&[]), &bob(), SERVICE_ALL_ACCESS), Ok(SERVICE_ALL_ACCESS));
}

#[test]
fn generic_rights_map_to_the_services() {
    assert_eq!(map_service_access(GENERIC_READ), 0x2008D);
    assert_eq!(map_service_access(GENERIC_WRITE), 0x20002);
    assert_eq!(map_service_access(GENERIC_EXECUTE), 0x20170);
    assert_eq!(map_service_access(GENERIC_ALL), SERVICE_ALL_ACCESS);
    assert_eq!(map_manager_access(GENERIC_READ), 0x20014);
    assert_eq!(map_manager_access(GENERIC_ALL), SC_MANAGER_ALL_ACCESS);
}

#[test]
fn a_service_starts_connects_takes_controls_and_stops() {
    let _drive = drive("life");
    create(&service("LifeSvc")).unwrap();
    let caller = (crate::win32::kobj::with(|k| k.new_pid(0, false)), 1);
    let Begin::Start(config) = begin_start("lifesvc", caller, &["-x".into()]).unwrap() else { panic!("not started") };
    assert_eq!(config.name, "LifeSvc");
    assert_eq!(status("LifeSvc").state, SERVICE_START_PENDING);
    // The same call made again waits; another caller's start is refused.
    assert_eq!(begin_start("LifeSvc", caller, &[]), Ok(Begin::Waiting));
    assert_eq!(begin_start("LifeSvc", (caller.0, 2), &[]), Err(ERROR_SERVICE_ALREADY_RUNNING));
    assert_eq!(start_progress("LifeSvc"), None);
    // Its process starts and its dispatcher connects.
    let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
    started("LifeSvc", pid);
    assert_eq!(connect(0x7FFF_FFF0), None, "a program not started as a service");
    assert_eq!(connect(pid), Some(("LifeSvc".to_string(), vec!["LifeSvc".to_string(), "-x".to_string()])));
    assert_eq!(start_progress("LifeSvc"), Some(Ok(())));
    // No handler yet: no controls.
    assert_eq!(send_control("LifeSvc", SERVICE_CONTROL_INTERROGATE), Err(ERROR_SERVICE_CANNOT_ACCEPT_CTRL));
    let handler = Handler { function: 0x1234, context: 0x55, ex: true };
    // Any name, for a service of its own process.
    let handle = register_handler(pid, "", handler).unwrap();
    assert_eq!(register_handler(0x7FFF_FFF1, "LifeSvc", handler), Err(ERROR_SERVICE_DOES_NOT_EXIST));
    let running = Status { service_type: 0x10, state: SERVICE_RUNNING, controls_accepted: SERVICE_ACCEPT_STOP, ..Status::default() };
    set_status(pid, handle, running).unwrap();
    assert_eq!(set_status(pid, handle + 1, running), Err(ERROR_INVALID_HANDLE));
    assert_eq!(set_status(pid, handle, Status { state: 9, ..running }), Err(ERROR_INVALID_PARAMETER));
    assert_eq!(status("LifeSvc"), Status { pid, ..running });
    assert_eq!(begin_start("LifeSvc", caller, &[]), Err(ERROR_SERVICE_ALREADY_RUNNING));
    // Controls it does not accept are refused.
    assert_eq!(send_control("LifeSvc", SERVICE_CONTROL_PAUSE), Err(ERROR_INVALID_SERVICE_CONTROL));
    assert_eq!(send_control("LifeSvc", SERVICE_CONTROL_SHUTDOWN), Err(ERROR_INVALID_SERVICE_CONTROL));
    // STOP goes to its handler, through the dispatcher.
    let number = send_control("LifeSvc", SERVICE_CONTROL_STOP).unwrap();
    assert!(!control_handled("LifeSvc", number));
    assert_eq!(take_control(pid), Some(("lifesvc".to_string(), handler, SERVICE_CONTROL_STOP, number)));
    assert_eq!(take_control(pid), None);
    set_status(pid, handle, Status { state: SERVICE_STOP_PENDING, controls_accepted: 0, ..running }).unwrap();
    control_done("LifeSvc", number);
    assert!(control_handled("LifeSvc", number));
    assert!(!all_stopped(pid));
    assert_eq!(send_control("LifeSvc", SERVICE_CONTROL_STOP), Err(ERROR_INVALID_SERVICE_CONTROL));
    set_status(pid, handle, Status { state: SERVICE_STOPPED, controls_accepted: 0, ..running }).unwrap();
    assert!(all_stopped(pid));
    assert_eq!(status("LifeSvc").pid, 0);
    assert_eq!(send_control("LifeSvc", SERVICE_CONTROL_STOP), Err(ERROR_SERVICE_NOT_ACTIVE));
    // It may be started again.
    assert!(matches!(begin_start("LifeSvc", caller, &[]), Ok(Begin::Start(_))));
}

#[test]
fn a_service_whose_process_ends_has_stopped() {
    let _drive = drive("ends");
    create(&service("EndSvc")).unwrap();
    let Begin::Start(_) = begin_start("EndSvc", (1, 1), &[]).unwrap() else { panic!() };
    let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
    started("EndSvc", pid);
    // It ended before it connected: StartService says so.
    crate::win32::kobj::with(|k| k.end(pid, 1));
    assert_eq!(start_progress("EndSvc"), Some(Err(ERROR_PROCESS_ABORTED)));
    assert_eq!(status("EndSvc").state, SERVICE_STOPPED);
    assert_eq!(status("EndSvc").win32_exit_code, ERROR_PROCESS_ABORTED);
    // Disabled services do not start.
    change("EndSvc", &Change { start: Some(SERVICE_DISABLED), ..Change::default() }).unwrap();
    assert_eq!(begin_start("EndSvc", (1, 1), &[]), Err(ERROR_SERVICE_DISABLED));
    assert_eq!(begin_start("NoSuchSvc", (1, 1), &[]), Err(ERROR_SERVICE_DOES_NOT_EXIST));
}

#[test]
fn the_program_and_its_command_line() {
    assert_eq!(program_of("\"C:\\Program Files\\Mozilla Maintenance Service\\maintenanceservice.exe\""), ("C:\\Program Files\\Mozilla Maintenance Service\\maintenanceservice.exe".to_string(), "\"C:\\Program Files\\Mozilla Maintenance Service\\maintenanceservice.exe\"".to_string()));
    assert_eq!(program_of("C:\\WINDOWS\\svc.exe -k netsvcs").0, "C:\\WINDOWS\\svc.exe");
    assert_eq!(program_of("C:\\Program Files\\App\\svc.exe /run").0, "C:\\Program Files\\App\\svc.exe");
}

// ── Through the API, as programs call it ──

#[test]
fn an_installer_creates_configures_and_deletes_a_service() {
    let _drive = drive("api");
    for ptr in [4, 8] {
        let (ctx, mut m) = process(alice(true), ptr);
        let scm = call(&ctx, &mut m, "OpenSCManagerW", &[0, 0, SC_MANAGER_ALL_ACCESS]);
        assert_ne!(scm, 0);
        let name = put_wide(&mut m, 0x1000, &format!("ApiSvc{ptr}"));
        let display = put_wide(&mut m, 0x1100, &format!("API Service {ptr}"));
        let path = put_wide(&mut m, 0x1200, "\"C:\\Program Files\\Api\\svc.exe\"");
        // No such service yet.
        assert_eq!(call(&ctx, &mut m, "OpenServiceW", &[scm, name, SERVICE_ALL_ACCESS]), 0);
        assert_eq!(error(&ctx), ERROR_SERVICE_DOES_NOT_EXIST);
        let service = call(&ctx, &mut m, "CreateServiceW", &[scm, name, display, SERVICE_ALL_ACCESS, 0x10, 3, 1, path, 0, 0, 0, 0, 0]);
        assert_ne!(service, 0, "error {}", error(&ctx));
        assert_eq!(call(&ctx, &mut m, "CreateServiceW", &[scm, name, display, SERVICE_ALL_ACCESS, 0x10, 3, 1, path, 0, 0, 0, 0, 0]), 0);
        assert_eq!(error(&ctx), ERROR_SERVICE_EXISTS);
        // QueryServiceConfigW: too small, then laid out.
        assert_eq!(call(&ctx, &mut m, "QueryServiceConfigW", &[service, 0, 0, 0x1F00]), 0);
        assert_eq!(error(&ctx), ERROR_INSUFFICIENT_BUFFER);
        let needed = m.read_u32(0x1F00).unwrap();
        assert_eq!(call(&ctx, &mut m, "QueryServiceConfigW", &[service, 0x2000, needed, 0x1F00]), 1);
        assert_eq!((m.read_u32(0x2000), m.read_u32(0x2004), m.read_u32(0x2008)), (Some(0x10), Some(3), Some(1)));
        let at = |m: &mut Sparse, field: u32| m.read_ptr(0x2000 + field).unwrap() as u32;
        let (path_at, display_at, account_at) = if ptr == 8 { (16, 56, 48) } else { (12, 32, 28) };
        let p = at(&mut m, path_at);
        assert_eq!(read_wide(&mut m, p), "\"C:\\Program Files\\Api\\svc.exe\"");
        let d = at(&mut m, display_at);
        assert_eq!(read_wide(&mut m, d), format!("API Service {ptr}"));
        let a = at(&mut m, account_at);
        assert_eq!(read_wide(&mut m, a), "LocalSystem");
        // Its description.
        let text = put_wide(&mut m, 0x1300, "Updates things.");
        let _ = m.write_ptr(0x1400, u64::from(text));
        assert_eq!(call(&ctx, &mut m, "ChangeServiceConfig2W", &[service, 1, 0x1400]), 1);
        assert_eq!(call(&ctx, &mut m, "QueryServiceConfig2W", &[service, 1, 0x3000, 0x200, 0x1F00]), 1);
        let d = m.read_ptr(0x3000).unwrap() as u32;
        assert_eq!(read_wide(&mut m, d), "Updates things.");
        // ChangeServiceConfigW: the start type only.
        assert_eq!(call(&ctx, &mut m, "ChangeServiceConfigW", &[service, SERVICE_NO_CHANGE, SERVICE_AUTO_START, SERVICE_NO_CHANGE, 0, 0, 0, 0, 0, 0, 0]), 1);
        assert_eq!(config_of(&format!("ApiSvc{ptr}")).start, SERVICE_AUTO_START);
        assert_eq!(config_of(&format!("ApiSvc{ptr}")).image_path, "\"C:\\Program Files\\Api\\svc.exe\"");
        // Its status: never started.
        assert_eq!(call(&ctx, &mut m, "QueryServiceStatusEx", &[service, 0, 0x4000, 8, 0x1F00]), 0);
        assert_eq!((error(&ctx), m.read_u32(0x1F00)), (ERROR_INSUFFICIENT_BUFFER, Some(36)));
        assert_eq!(call(&ctx, &mut m, "QueryServiceStatusEx", &[service, 0, 0x4000, 36, 0x1F00]), 1);
        assert_eq!((m.read_u32(0x4000), m.read_u32(0x4004), m.read_u32(0x401C)), (Some(0x10), Some(SERVICE_STOPPED), Some(0)));
        // Stopping what does not run.
        assert_eq!(call(&ctx, &mut m, "ControlService", &[service, SERVICE_CONTROL_STOP, 0x4100]), 0);
        assert_eq!(error(&ctx), ERROR_SERVICE_NOT_ACTIVE);
        assert_eq!(m.read_u32(0x4104), Some(SERVICE_STOPPED));
        // Its names.
        let _ = m.write_u32(0x1F00, 0x40);
        assert_eq!(call(&ctx, &mut m, "GetServiceKeyNameW", &[scm, display, 0x5000, 0x1F00]), 1);
        assert_eq!(read_wide(&mut m, 0x5000), format!("ApiSvc{ptr}"));
        let _ = m.write_u32(0x1F00, 2);
        assert_eq!(call(&ctx, &mut m, "GetServiceDisplayNameW", &[scm, name, 0x5000, 0x1F00]), 0);
        assert_eq!((error(&ctx), m.read_u32(0x1F00)), (ERROR_INSUFFICIENT_BUFFER, Some(format!("API Service {ptr}").len() as u32)));
        // Deleted: gone once its handle closes.
        assert_eq!(call(&ctx, &mut m, "DeleteService", &[service]), 1);
        assert!(find(&format!("ApiSvc{ptr}")).is_some());
        assert_eq!(call(&ctx, &mut m, "CloseServiceHandle", &[service]), 1);
        assert!(find(&format!("ApiSvc{ptr}")).is_none());
        assert_eq!(call(&ctx, &mut m, "CloseServiceHandle", &[service]), 0);
        assert_eq!(error(&ctx), ERROR_INVALID_HANDLE);
        assert_eq!(call(&ctx, &mut m, "CloseServiceHandle", &[scm]), 1);
    }
}

#[test]
fn an_unelevated_program_is_refused_what_needs_an_administrator() {
    let _drive = drive("unelevated");
    create(&service("Guarded")).unwrap();
    let (ctx, mut m) = process(alice(false), 4);
    assert_eq!(call(&ctx, &mut m, "OpenSCManagerW", &[0, 0, SC_MANAGER_ALL_ACCESS]), 0);
    assert_eq!(error(&ctx), ERROR_ACCESS_DENIED);
    let scm = call(&ctx, &mut m, "OpenSCManagerA", &[0, 0, SC_MANAGER_CONNECT]);
    assert_ne!(scm, 0);
    let _ = m.write_bytes(0x1000, b"Guarded\0");
    let name = put_wide(&mut m, 0x1100, "X");
    assert_eq!(call(&ctx, &mut m, "CreateServiceW", &[scm, name, 0, SERVICE_ALL_ACCESS, 0x10, 3, 1, name, 0, 0, 0, 0, 0]), 0);
    assert_eq!(error(&ctx), ERROR_ACCESS_DENIED);
    assert_eq!(call(&ctx, &mut m, "OpenServiceA", &[scm, 0x1000, SERVICE_ALL_ACCESS]), 0);
    assert_eq!(error(&ctx), ERROR_ACCESS_DENIED);
    let service = call(&ctx, &mut m, "OpenServiceA", &[scm, 0x1000, SERVICE_QUERY_STATUS]);
    assert_ne!(service, 0);
    // A handle is held to what it was opened for.
    assert_eq!(call(&ctx, &mut m, "DeleteService", &[service]), 0);
    assert_eq!(error(&ctx), ERROR_ACCESS_DENIED);
    assert_eq!(call(&ctx, &mut m, "QueryServiceStatus", &[service, 0x2000]), 1);
    assert_eq!(m.read_u32(0x2004), Some(SERVICE_STOPPED));
}

#[test]
fn a_services_security_is_read_and_changed_as_mozilla_does() {
    let _drive = drive("security");
    create(&service("SdSvc")).unwrap();
    let (ctx, mut m) = process(alice(true), 8);
    let scm = call(&ctx, &mut m, "OpenSCManagerW", &[0, 0, SC_MANAGER_ALL_ACCESS]);
    let name = put_wide(&mut m, 0x1000, "SdSvc");
    let service = call(&ctx, &mut m, "OpenServiceW", &[scm, name, SERVICE_ALL_ACCESS]);
    // Its DACL: the size first.
    assert_eq!(call(&ctx, &mut m, "QueryServiceObjectSecurity", &[service, 4, 0x2000, 0, 0x1F00]), 0);
    assert_eq!(error(&ctx), ERROR_INSUFFICIENT_BUFFER);
    let needed = m.read_u32(0x1F00).unwrap();
    assert_eq!(call(&ctx, &mut m, "QueryServiceObjectSecurity", &[service, 4, 0x2000, needed, 0x1F00]), 1);
    let sd = m.read_bytes(0x2000, needed as usize).unwrap();
    assert_eq!(dacl_of(&sd), dacl_of(&default_security()));
    assert!(sid_of(&sd, 4).is_none(), "only the DACL was asked for");
    // A new DACL that lets users start it, in an absolute descriptor.
    let users = Sid::parse(crate::win32::security::sid::USERS).unwrap();
    let mut aces = crate::win32::security::acl::parse(&dacl_of(&sd).unwrap()).unwrap();
    aces.push(crate::win32::security::acl::Ace::new(0, 0, SERVICE_START | SERVICE_STOP | SERVICE_QUERY_STATUS, users));
    let acl = crate::win32::security::acl::build(&aces);
    let _ = m.write_bytes(0x3000, &acl);
    // SECURITY_DESCRIPTOR (absolute, 64-bit): revision, control
    // (DACL present), owner, group, SACL, DACL.
    let _ = m.write_bytes(0x2800, &[1, 0, 4, 0, 0, 0, 0, 0]);
    let _ = m.write_ptr(0x2808, 0);
    let _ = m.write_ptr(0x2810, 0);
    let _ = m.write_ptr(0x2818, 0);
    let _ = m.write_ptr(0x2820, 0x3000);
    assert_eq!(call(&ctx, &mut m, "SetServiceObjectSecurity", &[service, 4, 0x2800]), 1);
    // The DACL changed, the owner stayed.
    let stored = security("SdSvc");
    assert_eq!(dacl_of(&stored).unwrap(), acl);
    assert_eq!(sid_of(&stored, 4), Sid::parse("S-1-5-18"));
    assert!(service_access("SdSvc", &bob(), SERVICE_START).is_ok());
}

/// What maintenanceservice.exe's installer does, call by call, in a 32-bit
/// and a 64-bit process: Users and INTERACTIVE get SERVICE_START |
/// SERVICE_STOP | GENERIC_READ through SetEntriesInAcl, in a new absolute
/// descriptor.
#[test]
fn users_may_start_a_service_after_mozillas_calls() {
    let _drive = drive("mozilla-acl");
    for ptr in [4u32, 8] {
        let service_name = format!("MozAcl{ptr}");
        create(&service(&service_name)).unwrap();
        let (ctx, mut m) = process(alice(true), ptr);
        let scm = call(&ctx, &mut m, "OpenSCManagerW", &[0, 0, SC_MANAGER_ALL_ACCESS]);
        let name = put_wide(&mut m, 0x1000, &service_name);
        let service = call(&ctx, &mut m, "OpenServiceW", &[scm, name, SERVICE_ALL_ACCESS]);
        let _ = call(&ctx, &mut m, "QueryServiceObjectSecurity", &[service, 4, 0x2000, 0, 0x1F00]);
        let needed = m.read_u32(0x1F00).unwrap();
        assert_eq!(call(&ctx, &mut m, "QueryServiceObjectSecurity", &[service, 4, 0x2000, needed, 0x1F00]), 1);
        assert_eq!(call(&ctx, &mut m, "GetSecurityDescriptorDacl", &[0x2000, 0x1F10, 0x1F18, 0x1F28]), 1);
        assert_eq!(m.read_u32(0x1F10), Some(1), "a DACL is there");
        let old = m.read_ptr(0x1F18).unwrap() as u32;
        // WinBuiltinUsersSid (27), WinInteractiveSid (11).
        for (kind, at) in [(27, 0x4000), (11, 0x4100)] {
            let _ = m.write_u32(0x1F20, 68);
            assert_eq!(call(&ctx, &mut m, "CreateWellKnownSid", &[kind, 0, at, 0x1F20]), 1, "{kind}");
        }
        // EXPLICIT_ACCESS_W: permissions, mode (SET_ACCESS), inheritance,
        // TRUSTEE (multiple, operation, TRUSTEE_IS_SID,
        // TRUSTEE_IS_WELL_KNOWN_GROUP, the SID); 32 or 48 bytes.
        for (index, sid) in [0x4000u32, 0x4100].into_iter().enumerate() {
            let (size, trustee) = if ptr == 8 { (48, 16) } else { (32, 12) };
            let at = 0x5000 + size * index as u32;
            let _ = m.write_bytes(at, &vec![0; size as usize]);
            for (offset, value) in [(0, 0x8000_0030), (4, 2), (8, 0)] {
                let _ = m.write_u32(at + offset, value);
            }
            let _ = m.write_u32(at + trustee + ptr + 4, 0); // TRUSTEE_IS_SID
            let _ = m.write_u32(at + trustee + ptr + 8, 5); // TRUSTEE_IS_WELL_KNOWN_GROUP
            let _ = m.write_ptr(at + trustee + if ptr == 8 { 24 } else { 16 }, u64::from(sid));
        }
        assert_eq!(call(&ctx, &mut m, "SetEntriesInAclW", &[2, 0x5000, old, 0x1F30]), 0, "{ptr}");
        let new = m.read_ptr(0x1F30).unwrap() as u32;
        assert_ne!(new, 0);
        assert_eq!(call(&ctx, &mut m, "InitializeSecurityDescriptor", &[0x6000, 1]), 1);
        assert_eq!(call(&ctx, &mut m, "SetSecurityDescriptorDacl", &[0x6000, 1, new, 0]), 1);
        assert_eq!(call(&ctx, &mut m, "SetServiceObjectSecurity", &[service, 4, 0x6000]), 1, "error {}", error(&ctx));
        let aces = crate::win32::security::acl::parse(&dacl_of(&security(&service_name)).unwrap());
        assert!(service_access(&service_name, &bob(), SERVICE_START | SERVICE_STOP | SERVICE_QUERY_CONFIG).is_ok(), "{ptr}: {aces:x?}");
        // An administrator unelevated is a user: the same.
        assert!(service_access(&service_name, &alice(false), SERVICE_QUERY_CONFIG | SERVICE_QUERY_STATUS).is_ok(), "{ptr}: {aces:x?}");
        // LocalSystem and Administrators keep theirs.
        assert!(service_access(&service_name, &alice(true), SERVICE_ALL_ACCESS).is_ok(), "{ptr}: {aces:x?}");
    }
}

/// InitializeSecurityDescriptor and SetSecurityDescriptorDacl/Owner/Group
/// write the absolute descriptor into memory, with 4- and 8-byte pointers
/// (they used to answer TRUE and write nothing).
#[test]
fn absolute_descriptors_are_built_in_memory() {
    for ptr in [4u32, 8] {
        let (ctx, mut m) = process(alice(true), ptr);
        let _ = m.write_bytes(0x6000, &[0xAA; 40]);
        assert_eq!(call(&ctx, &mut m, "InitializeSecurityDescriptor", &[0x6000, 1]), 1);
        let size = if ptr == 8 { 40 } else { 20 };
        let mut expected = vec![0u8; size];
        expected[0] = 1;
        assert_eq!(m.read_bytes(0x6000, size).unwrap(), expected);
        assert_eq!(call(&ctx, &mut m, "SetSecurityDescriptorDacl", &[0x6000, 1, 0x7000, 0]), 1);
        // (The NT layer's, for 32- and 64-bit programs.)
        let nt = |m: &mut Sparse, name: &str, args: &[u64]| crate::win32::nt::call(&ctx, m, name, args).unwrap().value;
        assert_eq!(nt(&mut m, "SetSecurityDescriptorOwner", &[0x6000, 0x7100, 1]), 1);
        assert_eq!(nt(&mut m, "SetSecurityDescriptorGroup", &[0x6000, 0x7200, 0]), 1);
        let head = m.read_bytes(0x6000, size).unwrap();
        let parts = descriptor::parts(&head, 0x6000, ptr == 8).unwrap();
        assert_eq!((parts.control, parts.owner, parts.group, parts.sacl, parts.dacl), (0x0004 | 0x0001, 0x7100, 0x7200, 0, 0x7000), "{ptr}");
        // No DACL again; a self-relative descriptor is refused.
        assert_eq!(call(&ctx, &mut m, "SetSecurityDescriptorDacl", &[0x6000, 0, 0x7000, 0]), 1);
        let parts = descriptor::parts(&m.read_bytes(0x6000, size).unwrap(), 0x6000, ptr == 8).unwrap();
        assert_eq!((parts.control, parts.dacl), (0x0001, 0));
        let _ = m.write_bytes(0x6800, &descriptor::self_relative(None, None, None));
        assert_eq!(call(&ctx, &mut m, "SetSecurityDescriptorDacl", &[0x6800, 1, 0x7000, 0]), 0);
        assert_eq!(error(&ctx), 1338);
    }
}

/// Runs each program CreateProcess starts as `.0`, alongside, as the
/// spawn tests' launcher does: here, a service's program.
struct Programs(fn(u32));

impl crate::win32::Launcher for Programs {
    fn start(&self, parent: &ApiContext, path: &[u8], command_line: &[u8], directory: &[u8], options: crate::win32::LaunchOptions) -> Result<u32, String> {
        assert!(options.service && options.suspended && options.hidden);
        let mut child = crate::win32::spawn::prepare(parent, path, command_line, directory, options, false);
        assert_eq!(child.state().borrow().token.user.name, "SYSTEM", "services run as LocalSystem");
        let pid = child.pid;
        // Nobody's child.
        assert_eq!(crate::win32::kobj::with(|k| k.processes.get(&pid).map(|p| p.parent)), Some(0));
        let program = self.0;
        std::thread::spawn(move || {
            while crate::win32::spawn::suspended(pid) {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            program(pid);
        });
        Ok(pid)
    }
}

fn caller_with(program: fn(u32), tag: &str) -> (Drive, ApiContext, Sparse) {
    let drive = drive(tag);
    std::fs::create_dir_all(drive.0.join("Svc")).unwrap();
    std::fs::write(drive.0.join("Svc/svc.exe"), crate::win32::spawn::stub_program("OTW_Nothing")).unwrap();
    let (ctx, m) = process(alice(true), 4);
    let launcher: std::rc::Rc<dyn crate::win32::Launcher> = std::rc::Rc::new(Programs(program));
    ctx.shared.borrow_mut().launcher = crate::win32::LauncherSlot(Some(launcher));
    (drive, ctx, m)
}

/// A service's program, standing in for its dispatcher and ServiceMain.
fn good_service(pid: u32) {
    let (name, args) = connect(pid).expect("started as a service");
    assert_eq!(args, [name.clone(), "go".to_string()]);
    let handle = register_handler(pid, &name, Handler { function: 1, context: 0, ex: false }).unwrap();
    let running = Status { service_type: 0x10, state: SERVICE_RUNNING, controls_accepted: SERVICE_ACCEPT_STOP, ..Status::default() };
    set_status(pid, handle, running).unwrap();
    // Its dispatcher: controls until it stops.
    loop {
        if let Some((name, _, control, number)) = take_control(pid) {
            assert_eq!(control, SERVICE_CONTROL_STOP);
            set_status(pid, handle, Status { state: SERVICE_STOPPED, controls_accepted: 0, ..running }).unwrap();
            control_done(&name, number);
        }
        if all_stopped(pid) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    crate::win32::kobj::with(|k| k.end(pid, 0));
}

fn crashing_service(pid: u32) {
    crate::win32::kobj::with(|k| k.end(pid, 0xC000_0005));
}

fn create_svc(ctx: &ApiContext, m: &mut Sparse, name: &str) -> u32 {
    let scm = call(ctx, m, "OpenSCManagerW", &[0, 0, SC_MANAGER_ALL_ACCESS]);
    let name = put_wide(m, 0x1000, name);
    let path = put_wide(m, 0x1100, "\"C:\\Svc\\svc.exe\" -service");
    call(ctx, m, "CreateServiceW", &[scm, name, 0, SERVICE_ALL_ACCESS, 0x10, 3, 1, path, 0, 0, 0, 0, 0])
}

#[test]
fn start_service_runs_the_program_and_control_service_stops_it() {
    let (_drive, ctx, mut m) = caller_with(good_service, "start");
    let service = create_svc(&ctx, &mut m, "RunSvc");
    assert_ne!(service, 0);
    // StartServiceW(service, 1, ["go"]).
    let go = put_wide(&mut m, 0x1200, "go");
    let _ = m.write_u32(0x1300, go);
    assert_eq!(call(&ctx, &mut m, "StartServiceW", &[service, 1, 0x1300]), 1, "error {}", error(&ctx));
    // Running, in a process of its own.
    for _ in 0..500 {
        if status("RunSvc").state == SERVICE_RUNNING {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    let running = status("RunSvc");
    assert_eq!(running.state, SERVICE_RUNNING);
    assert_ne!(running.pid, 0);
    assert_eq!(call(&ctx, &mut m, "StartServiceW", &[service, 0, 0]), 0);
    assert_eq!(error(&ctx), ERROR_SERVICE_ALREADY_RUNNING);
    // Stopped through its handler.
    assert_eq!(call(&ctx, &mut m, "ControlService", &[service, SERVICE_CONTROL_STOP, 0x2000]), 1, "error {}", error(&ctx));
    assert_eq!(m.read_u32(0x2004), Some(SERVICE_STOPPED));
}

#[test]
fn a_service_program_that_ends_at_once_fails_to_start() {
    let (_drive, ctx, mut m) = caller_with(crashing_service, "crash");
    let service = create_svc(&ctx, &mut m, "CrashSvc");
    assert_eq!(call(&ctx, &mut m, "StartServiceW", &[service, 0, 0]), 0);
    assert_eq!(error(&ctx), ERROR_PROCESS_ABORTED);
    assert_eq!(status("CrashSvc").state, SERVICE_STOPPED);
}

#[test]
fn a_service_whose_program_is_missing_does_not_start() {
    let (drive, ctx, mut m) = caller_with(good_service, "missing");
    let service = create_svc(&ctx, &mut m, "GoneSvc");
    std::fs::remove_file(drive.0.join("Svc/svc.exe")).unwrap();
    assert_eq!(call(&ctx, &mut m, "StartServiceW", &[service, 0, 0]), 0);
    assert_eq!(error(&ctx), 2);
    assert_eq!(status("GoneSvc").state, SERVICE_STOPPED);
}

#[test]
fn a_program_not_started_as_a_service_cannot_connect() {
    let (ctx, mut m) = process(alice(true), 4);
    // SERVICE_TABLE_ENTRYW: one entry, then NULLs.
    let name = put_wide(&mut m, 0x1000, "Mine");
    let _ = m.write_u32(0x2000, name);
    let _ = m.write_u32(0x2004, 0x401000);
    assert_eq!(call(&ctx, &mut m, "StartServiceCtrlDispatcherW", &[0x2000]), 0);
    assert_eq!(error(&ctx), ERROR_FAILED_SERVICE_CONTROLLER_CONNECT);
    assert_eq!(call(&ctx, &mut m, "StartServiceCtrlDispatcherW", &[0x3000]), 0);
    assert_eq!(error(&ctx), ERROR_INVALID_PARAMETER);
    assert_eq!(call(&ctx, &mut m, "RegisterServiceCtrlHandlerExW", &[name, 0x401000, 0]), 0);
    assert_eq!(error(&ctx), ERROR_SERVICE_DOES_NOT_EXIST);
    assert_eq!(call(&ctx, &mut m, "SetServiceStatus", &[0x5C00_9999, 0x2000]), 0);
    assert_eq!(error(&ctx), ERROR_INVALID_HANDLE);
}

#[test]
fn set_service_status_reads_service_status() {
    let _drive = drive("setstatus");
    create(&service("SetSvc")).unwrap();
    let (ctx, mut m) = process(local_system(), 8);
    let pid = ctx.shared.borrow().pid;
    let Begin::Start(_) = begin_start("SetSvc", (1, 1), &[]).unwrap() else { panic!() };
    started("SetSvc", pid);
    connect(pid).unwrap();
    let name = put_wide(&mut m, 0x1000, "SetSvc");
    let handle = call(&ctx, &mut m, "RegisterServiceCtrlHandlerW", &[name, 0x401000]);
    assert_ne!(handle, 0);
    // SERVICE_STATUS: type, state, accepted, exit codes, checkpoint, hint.
    let words: Vec<u8> = [0x10u32, SERVICE_START_PENDING, 0, 0, 0, 1, 3000].iter().flat_map(|w| w.to_le_bytes()).collect();
    let _ = m.write_bytes(0x2000, &words);
    assert_eq!(call(&ctx, &mut m, "SetServiceStatus", &[handle, 0x2000]), 1);
    let s = status("SetSvc");
    assert_eq!((s.state, s.checkpoint, s.wait_hint, s.pid), (SERVICE_START_PENDING, 1, 3000, pid));
}

#[test]
fn a_service_that_stops_with_an_error_keeps_its_exit_code() {
    // Mozilla's maintenance service, started with no command (`sc start
    // MozillaMaintenance`), reports SERVICE_STOPPED with
    // ERROR_INVALID_FUNCTION through SetServiceStatus: the service is
    // stopped, and its exit code is what QueryServiceStatus and `sc
    // query` then show ("Incorrect function").
    let _drive = drive("stopcode");
    create(&service("StopSvc")).unwrap();
    let (ctx, mut m) = process(local_system(), 8);
    let pid = ctx.shared.borrow().pid;
    let Begin::Start(_) = begin_start("StopSvc", (1, 1), &[]).unwrap() else { panic!() };
    started("StopSvc", pid);
    connect(pid).unwrap();
    let name = put_wide(&mut m, 0x1000, "StopSvc");
    let handle = call(&ctx, &mut m, "RegisterServiceCtrlHandlerW", &[name, 0x401000]);
    assert_ne!(handle, 0);
    // SERVICE_STATUS: type, state, accepted, exit codes, checkpoint, hint.
    let words: Vec<u8> = [0x10u32, SERVICE_STOPPED, 0, 1, 0, 0, 0].iter().flat_map(|w| w.to_le_bytes()).collect();
    let _ = m.write_bytes(0x2000, &words);
    assert_eq!(call(&ctx, &mut m, "SetServiceStatus", &[handle, 0x2000]), 1);
    let s = status("StopSvc");
    assert_eq!((s.state, s.win32_exit_code), (SERVICE_STOPPED, 1), "{s:?}");
}

/// ControlService of a service whose handler does not return gives up
/// after 30 seconds, also for a thread that comes off the CPU while it
/// waits and makes its call again (#2631); the control is sent once.
#[test]
fn control_service_made_again_gives_up_when_its_time_is_out() {
    use crate::win32::sync::limit_testing::{hold_clocks, until_it_ends, Worker};
    let _drive = drive("stuck");
    create(&service("StuckSvc")).unwrap();
    let (ctx, mut m) = process(local_system(), 4);
    let pid = ctx.shared.borrow().pid;
    let Begin::Start(_) = begin_start("StuckSvc", (1, 1), &[]).unwrap() else { panic!() };
    started("StuckSvc", pid);
    connect(pid).unwrap();
    register_handler(pid, "StuckSvc", Handler { function: 1, context: 0, ex: false }).unwrap();
    let scm = call(&ctx, &mut m, "OpenSCManagerW", &[0, 0, SC_MANAGER_ALL_ACCESS]);
    let name = put_wide(&mut m, 0x1000, "StuckSvc");
    let handle = call(&ctx, &mut m, "OpenServiceW", &[scm, name, SERVICE_ALL_ACCESS]);
    assert_ne!(handle, 0, "error {}", error(&ctx));
    hold_clocks();
    let mut worker = Worker::new(4);
    let control = ImportName::ByName("ControlService".into());
    for round in 0..2 {
        let (got, took) = until_it_ends(&ctx, &mut worker, &mut |memory| {
            crate::win32::dispatch_with_memory(&ctx, memory, "ADVAPI32.dll", &control, &[handle, SERVICE_CONTROL_INTERROGATE, 0x2000], 0).unwrap().value.into()
        });
        assert_eq!((got, error(&ctx)), (0, ERROR_SERVICE_REQUEST_TIMEOUT), "round {round}");
        assert!((WAIT_MS..=WAIT_MS + 20).contains(&took), "round {round}: {took} ms");
        assert!(take_control(pid).is_some(), "the control");
        assert!(take_control(pid).is_none(), "once");
    }
    crate::win32::kobj::with(|k| k.end(pid, 0));
}

// ── sc ──

#[test]
fn sc_options_are_name_equals_space_value() {
    let words = sc::words(r#"create Svc binPath= "C:\Program Files\a.exe -x" start= auto DisplayName= "My Svc""#);
    assert_eq!(words[2], "binPath=");
    let options = sc::options(&words[2..]);
    assert_eq!(options, [("binpath".to_string(), "C:\\Program Files\\a.exe -x".to_string()), ("start".into(), "auto".into()), ("displayname".into(), "My Svc".into())]);
}

#[test]
fn sc_says_what_windows_sc_says() {
    let status = Status { service_type: 0x10, state: SERVICE_RUNNING, controls_accepted: SERVICE_ACCEPT_STOP, pid: 1234, ..Status::default() };
    let text = sc::status_text("MozillaMaintenance", &status, true);
    assert!(text.contains("SERVICE_NAME: MozillaMaintenance\r\n"));
    assert!(text.contains("TYPE               : 10  WIN32_OWN_PROCESS"));
    assert!(text.contains("STATE              : 4  RUNNING"));
    assert!(text.contains("(STOPPABLE, NOT_PAUSABLE, IGNORES_SHUTDOWN)"));
    assert!(text.contains("PID                : 1234"));
    assert_eq!(sc::failure_text("OpenService", 1060), "[SC] OpenService FAILED 1060:\r\n\r\nThe specified service does not exist as an installed service.\r\n\r\n");
}

#[test]
fn sc_creates_queries_and_deletes() {
    let _drive = drive("sc");
    let (ctx, mut m) = process(alice(true), 4);
    let run = |m: &mut Sparse, line: &str| sc::command(&ctx, m, &sc::words(line));
    let (text, code) = run(&mut m, r#"create ScSvc binPath= "C:\Svc\svc.exe" start= auto DisplayName= "Sc Service""#);
    assert_eq!((text.as_str(), code), ("[SC] CreateService SUCCESS\r\n", 0));
    assert_eq!(config_of("ScSvc").start, SERVICE_AUTO_START);
    let (text, code) = run(&mut m, "qc ScSvc");
    assert_eq!(code, 0);
    assert!(text.contains("BINARY_PATH_NAME   : C:\\Svc\\svc.exe") && text.contains("START_TYPE         : 2   AUTO_START"), "{text}");
    let (text, code) = run(&mut m, "query ScSvc");
    assert!(code == 0 && text.contains("1  STOPPED"), "{text}");
    let (_, code) = run(&mut m, "config ScSvc start= disabled");
    assert_eq!(code, 0);
    let (text, code) = run(&mut m, "start ScSvc");
    assert_eq!(code, ERROR_SERVICE_DISABLED, "{text}");
    let (text, code) = run(&mut m, "stop ScSvc");
    assert!(code == ERROR_SERVICE_NOT_ACTIVE && text.starts_with("[SC] ControlService FAILED 1062:"), "{text}");
    let (text, code) = run(&mut m, "delete ScSvc");
    assert_eq!((text.as_str(), code), ("[SC] DeleteService SUCCESS\r\n", 0));
    assert!(find("ScSvc").is_none());
    let (text, code) = run(&mut m, "query ScSvc");
    assert!(code == ERROR_SERVICE_DOES_NOT_EXIST && text.starts_with("[SC] OpenService FAILED 1060:"), "{text}");
    // An unelevated user may look, not create.
    let (ctx, mut m) = process(alice(false), 4);
    let (text, code) = sc::command(&ctx, &mut m, &sc::words("create Nope binPath= C:\\x.exe"));
    assert!(code == ERROR_ACCESS_DENIED && text.starts_with("[SC] OpenSCManager FAILED 5:"), "{text}");
}

// ── At boot, and shutting down (#143) ──

fn auto(name: &str, dependencies: &[&str]) -> Config {
    Config { start: SERVICE_AUTO_START, dependencies: dependencies.iter().map(|d| d.to_string()).collect(), ..service(name) }
}

fn planned(steps: &[boot::Planned]) -> Vec<String> {
    steps
        .iter()
        .map(|p| match p {
            boot::Planned::Start { name, needs } if needs.is_empty() => name.clone(),
            boot::Planned::Start { name, needs } => format!("{name}<{}", needs.join(",")),
            boot::Planned::Fail { name, error } => format!("{name}!{error}"),
        })
        .collect()
}

#[test]
fn automatic_services_start_after_what_they_depend_on() {
    let mut demand = service("Rpc2");
    demand.start = SERVICE_DEMAND_START;
    let mut disabled = auto("Off", &[]);
    disabled.start = SERVICE_DISABLED;
    let services = [
        // Named first, but it needs Zeta, which needs Rpc2 (started on
        // demand: started for it) and Windows' own RpcSs (OTW's, built in).
        auto("Alpha", &["Zeta"]),
        auto("Zeta", &["rpc2", "RpcSs"]),
        demand,
        disabled,
        auto("Beta", &[]),
    ];
    let plan = boot::plan(&services, &[]);
    assert_eq!(planned(&plan.first), ["Rpc2", "Zeta<Rpc2", "Alpha<Zeta", "Beta"]);
    assert!(plan.delayed.is_empty());
}

#[test]
fn what_cannot_start_is_said_and_holds_up_only_its_dependents() {
    let services = [
        // A dependency that is not there: 1075; a circle: 1059; what
        // depends on either: 1068. The rest start.
        auto("Lost", &["NoSuchService"]),
        auto("NeedsLost", &["Lost"]),
        auto("Ping", &["Pong"]),
        auto("Pong", &["Ping"]),
        auto("Fine", &[]),
    ];
    let plan = boot::plan(&services, &[]);
    assert_eq!(planned(&plan.first), ["Fine", "Lost!1075", "NeedsLost!1068", "Pong!1059", "Ping!1068"]);
}

#[test]
fn group_dependencies_delayed_services_and_drivers() {
    let mut grouped = auto("Member", &[]);
    grouped.group = "Net Group".into();
    let mut other = auto("Early", &[]);
    other.group = "First".into();
    let mut late = auto("Late", &["Helper"]);
    late.delayed = true;
    let mut helper = service("Helper");
    helper.start = SERVICE_DEMAND_START;
    let mut driver = auto("Drv", &[]);
    driver.service_type = SERVICE_KERNEL_DRIVER;
    let services = vec![auto("Client", &["+net group", "Drv"]), grouped, other, late, helper, driver];
    // ServiceGroupOrder: "First" before the rest. A group's automatic
    // members come before what depends on the group; a driver (OTW loads
    // none) is neither started nor waited for; the delayed service and
    // what it needs come after the rest.
    let plan = boot::plan(&services, &["First".to_string()]);
    assert_eq!(planned(&plan.first), ["Early", "Member", "Client<Member"]);
    assert_eq!(planned(&plan.delayed), ["Helper", "Late<Helper"]);
    // What a delayed service needs that started already is not started
    // again.
    let mut needed_early = auto("Early2", &["Helper"]);
    needed_early.group = "First".into();
    let mut services = services;
    services.push(needed_early);
    let plan = boot::plan(&services, &["First".to_string()]);
    assert_eq!(planned(&plan.first), ["Early", "Helper", "Early2<Helper", "Member", "Client<Member"]);
    assert_eq!(planned(&plan.delayed), ["Late<Helper"]);
}

#[test]
fn group_dependencies_and_the_delayed_flag_are_kept_as_windows_keeps_them() {
    let _drive = drive("groupdeps");
    let mut config = auto("GrpDep", &["RpcSs", "+NetworkProvider"]);
    config.delayed = true;
    create(&config).unwrap();
    let path = format!("{SERVICES}\\GrpDep");
    assert_eq!(crate::win32::registry::query(&path, "DependOnService").unwrap(), (7, b"RpcSs\0".to_vec()));
    assert_eq!(crate::win32::registry::query(&path, "DependOnGroup").unwrap(), (7, b"NetworkProvider\0".to_vec()));
    assert_eq!(crate::win32::registry::query(&path, "DelayedAutostart").unwrap(), (4, 1u32.to_le_bytes().to_vec()));
    let read = config_of("GrpDep");
    assert_eq!(read.dependencies, ["RpcSs", "+NetworkProvider"]);
    assert!(read.delayed);
    // ChangeServiceConfig2(SERVICE_CONFIG_DELAYED_AUTO_START_INFO), and
    // QueryServiceConfig2 of it.
    let (ctx, mut m) = process(alice(true), 4);
    let scm = call(&ctx, &mut m, "OpenSCManagerW", &[0, 0, SC_MANAGER_ALL_ACCESS]);
    let name = put_wide(&mut m, 0x1000, "GrpDep");
    let svc = call(&ctx, &mut m, "OpenServiceW", &[scm, name, SERVICE_ALL_ACCESS]);
    let _ = m.write_u32(0x2000, 0);
    assert_eq!(call(&ctx, &mut m, "ChangeServiceConfig2W", &[svc, 3, 0x2000]), 1);
    assert!(!config_of("GrpDep").delayed);
    let _ = m.write_u32(0x2000, 1);
    assert_eq!(call(&ctx, &mut m, "ChangeServiceConfig2W", &[svc, 3, 0x2000]), 1);
    let _ = m.write_u32(0x3000, 0xFFFF);
    assert_eq!(call(&ctx, &mut m, "QueryServiceConfig2W", &[svc, 3, 0x3000, 4, 0x3100]), 1);
    assert_eq!(m.read_u32(0x3000), Some(1));
    // sc: `start= delayed-auto`, and qc says so.
    let (text, code) = sc::command(&ctx, &mut m, &sc::words("create ScLate binPath= C:\\Svc\\svc.exe start= delayed-auto"));
    assert_eq!(code, 0, "{text}");
    assert!(config_of("ScLate").delayed);
    let (text, _) = sc::command(&ctx, &mut m, &sc::words("qc ScLate"));
    assert!(text.contains("START_TYPE         : 2   AUTO_START  (DELAYED)"), "{text}");
    let (_, code) = sc::command(&ctx, &mut m, &sc::words("config ScLate start= auto depend= BtX/+Grp"));
    assert_eq!(code, 0);
    let late = config_of("ScLate");
    assert!(!late.delayed);
    assert_eq!(late.dependencies, ["BtX", "+Grp"]);
}

/// The controls the boot test's services got.
fn boot_controls() -> MutexGuard<'static, Vec<(String, u32)>> {
    static CONTROLS: OnceLock<Mutex<Vec<(String, u32)>>> = OnceLock::new();
    CONTROLS.get_or_init(|| Mutex::new(Vec::new())).lock().unwrap_or_else(|p| p.into_inner())
}

/// A service's program for the boot test: running at once; it takes
/// STOP and (but `BtI`) SHUTDOWN, and stops on either.
fn boot_service(pid: u32) {
    let (name, args) = connect(pid).expect("started as a service");
    assert_eq!(args, [name.clone()], "no arguments at boot");
    let handle = register_handler(pid, &name, Handler { function: 1, context: 0, ex: true }).unwrap();
    let accepts = if name == "BtI" { SERVICE_ACCEPT_STOP } else { SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN };
    let running = Status { service_type: 0x10, state: SERVICE_RUNNING, controls_accepted: accepts, ..Status::default() };
    set_status(pid, handle, running).unwrap();
    loop {
        if let Some((service, _, control, number)) = take_control(pid) {
            boot_controls().push((name.clone(), control));
            set_status(pid, handle, Status { state: SERVICE_STOPPED, controls_accepted: 0, ..running }).unwrap();
            control_done(&service, number);
        }
        if all_stopped(pid) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    crate::win32::kobj::with(|k| k.end(pid, 0));
}

#[test]
fn services_exe_starts_the_automatic_services_at_boot_and_shuts_them_down() {
    let drive = drive("boot");
    std::fs::create_dir_all(drive.0.join("Svc")).unwrap();
    std::fs::write(drive.0.join("Svc/svc.exe"), crate::win32::spawn::stub_program("OTW_Nothing")).unwrap();
    let svc = |name: &str, start: u32, dependencies: &[&str]| Config {
        image_path: "\"C:\\Svc\\svc.exe\"".into(),
        start,
        dependencies: dependencies.iter().map(|d| d.to_string()).collect(),
        ..service(name)
    };
    create(&svc("BtA", SERVICE_AUTO_START, &[])).unwrap();
    create(&svc("BtB", SERVICE_AUTO_START, &["BtA", "RpcSs"])).unwrap();
    create(&svc("BtC", SERVICE_DEMAND_START, &[])).unwrap();
    create(&Config { delayed: true, ..svc("BtD", SERVICE_AUTO_START, &["BtC"]) }).unwrap();
    create(&svc("BtE", SERVICE_AUTO_START, &["NoSuchSvc"])).unwrap();
    create(&svc("BtF", SERVICE_AUTO_START, &["BtG"])).unwrap();
    create(&Config { image_path: "C:\\Missing\\gone.exe".into(), ..svc("BtG", SERVICE_AUTO_START, &[]) }).unwrap();
    create(&svc("BtH", SERVICE_DISABLED, &[])).unwrap();
    create(&Config { group: "BtGrp".into(), ..svc("BtI", SERVICE_AUTO_START, &[]) }).unwrap();
    create(&svc("BtJ", SERVICE_AUTO_START, &["+BtGrp"])).unwrap();
    create(&svc("BtK", SERVICE_DEMAND_START, &[])).unwrap();
    // services.exe: LocalSystem, starting them through its launcher.
    let (ctx, mut m) = process(local_system(), 4);
    let launcher: std::rc::Rc<dyn crate::win32::Launcher> = std::rc::Rc::new(Programs(boot_service));
    ctx.shared.borrow_mut().launcher = crate::win32::LauncherSlot(Some(launcher));
    let outcome = boot::run(&ctx, &mut m, 0);
    let said: Vec<String> = outcome
        .iter()
        .map(|(name, result)| match result {
            Ok(()) => name.clone(),
            Err(code) => format!("{name}!{code}"),
        })
        .collect();
    // In dependency order, the delayed one last; a missing program (2)
    // holds up only what depends on it (1068); a missing dependency: 1075.
    assert_eq!(said, ["BtA", "BtB", "BtE!1075", "BtG!2", "BtF!1068", "BtI", "BtJ", "BtC", "BtD"]);
    for name in ["BtA", "BtB", "BtC", "BtD", "BtI", "BtJ"] {
        let s = status(name);
        assert_eq!(s.state, SERVICE_RUNNING, "{name}");
        assert!(is_service_process(s.pid), "{name}");
    }
    for name in ["BtE", "BtF", "BtG", "BtH", "BtK"] {
        assert_eq!(status(name).state, SERVICE_STOPPED, "{name}");
    }
    // Only the system sends SERVICE_CONTROL_SHUTDOWN.
    assert_eq!(send_control("BtA", SERVICE_CONTROL_SHUTDOWN), Err(ERROR_INVALID_SERVICE_CONTROL));
    // Shutting down: SERVICE_CONTROL_SHUTDOWN to those that accept it
    // (not BtI), until they stop.
    let names: Vec<String> = ["BtA", "BtB", "BtC", "BtD", "BtI", "BtJ"].iter().map(|s| s.to_string()).collect();
    let sent = shutdown_services(&names);
    assert_eq!(sent.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["BtA", "BtB", "BtC", "BtD", "BtJ"]);
    for _ in 0..2000 {
        if shutdown_done(&sent) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert!(shutdown_done(&sent));
    {
        let controls = boot_controls();
        for name in ["BtA", "BtB", "BtC", "BtD", "BtJ"] {
            assert!(controls.contains(&(name.to_string(), SERVICE_CONTROL_SHUTDOWN)), "{name}: {controls:?}");
        }
        assert!(!controls.iter().any(|(n, _)| n == "BtI"));
    }
    assert_eq!(status("BtI").state, SERVICE_RUNNING);
    // (On bare metal BtI's process is ended with the rest; here, stopped.)
    send_control("BtI", SERVICE_CONTROL_STOP).unwrap();
    for _ in 0..2000 {
        if status("BtI").state == SERVICE_STOPPED {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert_eq!(status("BtI").state, SERVICE_STOPPED);
    assert_eq!(shutdown_wait_ms(), 5_000);
}

#[test]
fn services_exe_is_built_in() {
    assert!(crate::win32::spawn::builtin_program("services.exe").is_some());
    assert_eq!(boot::PROGRAM, "C:\\WINDOWS\\SYSTEM\\services.exe");
}

#[test]
fn a_64_bit_handler_above_4_gib_is_kept_whole() {
    // #280: RegisterServiceCtrlHandlerEx kept the low 32 bits of it.
    use crate::win32::nt6::testing::{Calls, HIGH};
    let _drive = drive("highhandler");
    create(&service("HighSvc")).unwrap();
    let (ctx, sparse) = process(local_system(), 8);
    let mut m = Calls::new(sparse);
    let pid = ctx.shared.borrow().pid;
    let Begin::Start(_) = begin_start("HighSvc", (1, 1), &[]).unwrap() else { panic!() };
    started("HighSvc", pid);
    connect(pid).unwrap();
    let name = 0x1000;
    let bytes: Vec<u8> = "HighSvc".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    m.write_bytes(name, &bytes).unwrap();
    // #283: and its context, a pointer above 4 GiB too.
    let args = crate::kernel::syscall::Args::new(vec![u64::from(name), HIGH, 0x1_0000_0042], true);
    let import = ImportName::ByName("RegisterServiceCtrlHandlerExW".into());
    let outcome = crate::win32::x64::call(&ctx, &mut m, "ADVAPI32.dll", &import, &args, 0).expect("handled");
    assert_ne!(outcome.value, 0, "error {}", error(&ctx));
    send_control("HighSvc", SERVICE_CONTROL_INTERROGATE).unwrap();
    let (_, handler, control, _) = take_control(pid).expect("a control for the handler");
    assert_eq!(control, SERVICE_CONTROL_INTERROGATE);
    assert_eq!(crate::win32::x64::code_target(&ctx, handler.function), HIGH);
    assert_ne!(u64::from(handler.function), HIGH & 0xFFFF_FFFF, "not the low half");
    assert_eq!(handler.context, 0x1_0000_0042, "the context whole");
}

#[test]
fn a_handlers_context_is_its_own_argument_not_the_handler_4_gib_above_it() {
    // #2365: the context was the first argument with its low half that
    // does not fit 32 bits, here the handler.
    use crate::win32::nt6::testing::{Calls, HIGH};
    let _drive = drive("lowcontext");
    create(&service("LowCtxSvc")).unwrap();
    let (ctx, sparse) = process(local_system(), 8);
    let mut m = Calls::new(sparse);
    let pid = ctx.shared.borrow().pid;
    let Begin::Start(_) = begin_start("LowCtxSvc", (1, 1), &[]).unwrap() else { panic!() };
    started("LowCtxSvc", pid);
    connect(pid).unwrap();
    let name = 0x1000;
    let bytes: Vec<u8> = "LowCtxSvc".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    m.write_bytes(name, &bytes).unwrap();
    let args = crate::kernel::syscall::Args::new(vec![u64::from(name), HIGH, HIGH & 0xFFFF_FFFF], true);
    let import = ImportName::ByName("RegisterServiceCtrlHandlerExW".into());
    let outcome = crate::win32::x64::call(&ctx, &mut m, "ADVAPI32.dll", &import, &args, 0).expect("handled");
    assert_ne!(outcome.value, 0, "error {}", error(&ctx));
    send_control("LowCtxSvc", SERVICE_CONTROL_INTERROGATE).unwrap();
    let (_, handler, _, _) = take_control(pid).expect("a control for the handler");
    assert_eq!(handler.context, HIGH & 0xFFFF_FFFF);
}
