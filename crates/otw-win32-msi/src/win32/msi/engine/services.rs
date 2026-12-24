//! Services (#38), as Microsoft documents the `ServiceInstall` and
//! `ServiceControl` tables and their actions.
//!
//! - InstallServices: each `ServiceInstall` service of a component being
//!   installed goes where the service control manager keeps it,
//!   `HKLM\SYSTEM\CurrentControlSet\Services\<Name>` (`Type`, `Start`,
//!   `ErrorControl`, `ImagePath` — the component's key file, quoted, and
//!   its `Arguments` —, `DisplayName`, `ObjectName`, `Group`,
//!   `DependOnService`/`DependOnGroup`, `Description`), where OTW's
//!   manager (`services`) finds it; written as registry values are, so a
//!   failed install takes it out again. A service that cannot be installed
//!   stops the install only when msidbServiceInstallErrorControlVital.
//! - StartServices, StopServices, DeleteServices: each `ServiceControl`
//!   row's events for its component being installed (Start 0x1, Stop 0x2,
//!   Delete 0x8) or removed (0x10, 0x20, 0x80), through
//!   [`System::control_service`]. A service that does not start stops the
//!   install (error 1920); one that is not running needs no stop, one that
//!   is not there no delete; another stop or delete failure is logged
//!   (1921, 1922). A service started or stopped is put back if the install
//!   fails later.
//!
//! Not yet: the `Wait` column (the manager is not waited on: a start goes
//! on while the service is START_PENDING), stopping the services that
//! depend on one stopped, `MsiServiceConfig`/`MsiServiceConfigFailureActions`
//! and the `Password` column.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{Message, Request, Session, System, Undo, ERROR_INSTALL_FAILURE, REG_DWORD, REG_EXPAND_SZ, REG_MULTI_SZ, REG_SZ};

/// Where the service control manager keeps services.
pub const SERVICES: &str = "HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Services";

pub const ERROR_CALL_NOT_IMPLEMENTED: u32 = 120;
pub const ERROR_SERVICE_ALREADY_RUNNING: u32 = 1056;
pub const ERROR_SERVICE_DOES_NOT_EXIST: u32 = 1060;
pub const ERROR_SERVICE_NOT_ACTIVE: u32 = 1062;
pub const ERROR_SERVICE_MARKED_FOR_DELETE: u32 = 1072;

/// What the service control manager is asked to do with a service.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServiceControl {
    /// StartService, with these arguments.
    Start(Vec<String>),
    /// ControlService(SERVICE_CONTROL_STOP).
    Stop,
    /// DeleteService (a running service is stopped first).
    Delete,
}

/// msidbServiceInstallErrorControlVital.
const VITAL: i32 = 0x8000;

/// The ServiceControl events: (start, stop, delete) for a component being
/// installed and for one being removed.
const INSTALL_EVENTS: [i32; 3] = [0x1, 0x2, 0x8];
const UNINSTALL_EVENTS: [i32; 3] = [0x10, 0x20, 0x80];

/// A formatted list with `[~]` (a null) between its names.
fn names(text: &str) -> Vec<String> {
    text.split('\0').map(str::trim).filter(|name| !name.is_empty()).map(String::from).collect()
}

/// REG_MULTI_SZ data of `items`.
fn multi_sz(items: &[&str]) -> Vec<u8> {
    let mut data: Vec<u8> = items.iter().flat_map(|item| item.bytes().chain([0])).collect();
    data.push(0);
    data
}

impl Session {
    pub(super) fn install_services(&mut self, sys: &mut dyn System) -> Result<(), u32> {
        let db = self.db.clone();
        for record in db.records("ServiceInstall") {
            let component = record.str("Component_");
            let Some(state) = self.components.get(component).filter(|c| c.request == Request::Local).cloned() else { continue };
            let name = self.format(record.str("Name"));
            let error_control = record.int("ErrorControl").unwrap_or(1);
            let (service_type, start) = (record.int("ServiceType").unwrap_or(0x10), record.int("StartType").unwrap_or(3));
            // The service's program: the component's key file.
            let program = self.file_path(&state.key_path);
            let valid = !name.is_empty()
                && name.len() <= 256
                && !name.contains(['\\', '/'])
                && matches!(service_type & !0x100, 0x10 | 0x20)
                && matches!(start, 2..=4)
                && matches!(error_control & !VITAL, 0 | 1 | 3);
            let Some(program) = program.filter(|_| valid) else {
                let text = format!("Service '{name}' ({name}) could not be installed. Verify that you have sufficient privileges to install system services.");
                self.note(format!("Error 1923. {text}"));
                if error_control & VITAL != 0 {
                    self.messages.push(Message::Error(text));
                    return Err(ERROR_INSTALL_FAILURE);
                }
                continue;
            };
            let arguments = self.format(record.str("Arguments"));
            let image = if arguments.trim().is_empty() { format!("\"{program}\"") } else { format!("\"{program}\" {}", arguments.trim()) };
            let display = match self.format(record.str("DisplayName")) {
                display if display.trim().is_empty() => name.clone(),
                display => display,
            };
            let account = match self.format(record.str("StartName")) {
                account if account.is_empty() => "LocalSystem".to_string(),
                account => account,
            };
            let key = format!("{SERVICES}\\{name}");
            self.note(format!("InstallServices: {name} ({display}): {image}"));
            self.set_value(sys, &key, "Type", REG_DWORD, &(service_type as u32).to_le_bytes());
            self.set_value(sys, &key, "Start", REG_DWORD, &(start as u32).to_le_bytes());
            self.set_value(sys, &key, "ErrorControl", REG_DWORD, &((error_control & !VITAL) as u32).to_le_bytes());
            self.set_value(sys, &key, "ImagePath", REG_EXPAND_SZ, image.as_bytes());
            self.set_value(sys, &key, "DisplayName", REG_SZ, display.as_bytes());
            self.set_value(sys, &key, "ObjectName", REG_SZ, account.as_bytes());
            let group = self.format(record.str("LoadOrderGroup"));
            if group.trim().is_empty() {
                self.delete_value(sys, &key, "Group");
            } else {
                self.set_value(sys, &key, "Group", REG_SZ, group.as_bytes());
            }
            // Services in DependOnService, `+Group`s in DependOnGroup.
            let dependencies = names(&self.format(record.str("Dependencies")));
            let services: Vec<&str> = dependencies.iter().map(String::as_str).filter(|d| !d.starts_with('+')).collect();
            let groups: Vec<&str> = dependencies.iter().filter_map(|d| d.strip_prefix('+')).filter(|g| !g.is_empty()).collect();
            for (value, items) in [("DependOnService", services), ("DependOnGroup", groups)] {
                if items.is_empty() {
                    self.delete_value(sys, &key, value);
                } else {
                    self.set_value(sys, &key, value, REG_MULTI_SZ, &multi_sz(&items));
                }
            }
            // An empty Description keeps the service's; `[~]` erases it.
            let raw = record.str("Description");
            let description = self.format(raw);
            if raw.contains("[~]") && description.trim_matches('\0').trim().is_empty() {
                self.delete_value(sys, &key, "Description");
            } else if !description.is_empty() {
                self.set_value(sys, &key, "Description", REG_SZ, description.trim_end_matches('\0').as_bytes());
            }
        }
        Ok(())
    }

    /// StartServices, StopServices or DeleteServices.
    pub(super) fn control_services(&mut self, sys: &mut dyn System, action: &str) -> Result<(), u32> {
        let event = match action {
            "StartServices" => 0,
            "StopServices" => 1,
            _ => 2,
        };
        let db = self.db.clone();
        for record in db.records("ServiceControl") {
            let events = record.int("Event").unwrap_or(0);
            let wanted = match self.components.get(record.str("Component_")).map(|c| c.request) {
                Some(Request::Local) => events & INSTALL_EVENTS[event] != 0,
                Some(Request::Absent) => events & UNINSTALL_EVENTS[event] != 0,
                _ => false,
            };
            if !wanted {
                continue;
            }
            let name = self.format(record.str("Name"));
            let control = match event {
                0 => ServiceControl::Start(names(&self.format(record.str("Arguments")))),
                1 => ServiceControl::Stop,
                _ => ServiceControl::Delete,
            };
            let result = sys.control_service(&name, &control);
            self.note(format!("{action}: {name}: {result:?}"));
            match (&control, result) {
                (ServiceControl::Start(_), Ok(())) => self.undo.push(Undo::Service(name, ServiceControl::Stop)),
                (ServiceControl::Stop, Ok(())) => self.undo.push(Undo::Service(name, ServiceControl::Start(Vec::new()))),
                (_, Ok(())) => {}
                (ServiceControl::Start(_), Err(ERROR_SERVICE_ALREADY_RUNNING)) => {}
                (ServiceControl::Start(_), Err(code)) => {
                    let text = format!("Service '{name}' ({name}) failed to start. Verify that you have sufficient privileges to start system services.");
                    self.note(format!("Error 1920 ({code}). {text}"));
                    self.messages.push(Message::Error(text));
                    return Err(ERROR_INSTALL_FAILURE);
                }
                (ServiceControl::Stop | ServiceControl::Delete, Err(ERROR_SERVICE_NOT_ACTIVE | ERROR_SERVICE_DOES_NOT_EXIST | ERROR_SERVICE_MARKED_FOR_DELETE)) => {}
                (ServiceControl::Stop, Err(code)) => self.note(format!("Warning 1921 ({code}). Service '{name}' ({name}) could not be stopped.")),
                (ServiceControl::Delete, Err(code)) => self.note(format!("Warning 1922 ({code}). Service '{name}' ({name}) could not be deleted.")),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use crate::win32::msi::{
        db::{self, Database, Value},
        engine::*,
        products,
        testing::{self, i, s, MemSystem, PRODUCT},
    };

    const KEY: &str = "HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Services\\TestSvc";

    /// The test package with its runtime.dll's component (`Runtime`, its
    /// key file) installing service TestSvc, started on install, stopped
    /// and deleted on removal; with `fail`, an error action after
    /// StartServices.
    fn service_package(start: i32, error_control: i32, fail: bool) -> Vec<u8> {
        testing::package_with(PRODUCT, "1.0", true, true, |tables, _| {
            for (name, _, rows) in tables.iter_mut() {
                match *name {
                    "InstallExecuteSequence" => {
                        rows.extend([
                            vec![s("StopServices"), s(""), i(1900)],
                            vec![s("DeleteServices"), s(""), i(2000)],
                            vec![s("InstallServices"), s(""), i(5800)],
                            vec![s("StartServices"), s(""), i(5900)],
                        ]);
                        if fail {
                            rows.push(vec![s("Stop"), s(""), i(5950)]);
                        }
                    }
                    "CustomAction" => rows.push(vec![s("Stop"), i(19), s(""), s("Stopped.")]),
                    _ => {}
                }
            }
            let text = |name: &'static str| db::string_column(name, false, true);
            tables.push((
                "ServiceInstall",
                vec![
                    db::string_column("ServiceInstall", true, false),
                    db::string_column("Name", false, false),
                    text("DisplayName"),
                    db::int_column("ServiceType", 4, false, false),
                    db::int_column("StartType", 4, false, false),
                    db::int_column("ErrorControl", 4, false, false),
                    text("LoadOrderGroup"),
                    text("Dependencies"),
                    text("StartName"),
                    text("Password"),
                    text("Arguments"),
                    db::string_column("Component_", false, false),
                    text("Description"),
                ],
                vec![vec![
                    s("Svc"),
                    s("TestSvc"),
                    s("[ProductName] Service"),
                    i(0x10),
                    i(start),
                    i(error_control),
                    s(""),
                    s("RpcSs[~]+NetworkProvider[~][~]"),
                    s(""),
                    s(""),
                    s("--service"),
                    s("Runtime"),
                    s("Runs the tests."),
                ]],
            ));
            tables.push((
                "ServiceControl",
                vec![
                    db::string_column("ServiceControl", true, false),
                    db::string_column("Name", false, false),
                    db::int_column("Event", 2, false, false),
                    text("Arguments"),
                    db::int_column("Wait", 2, false, true),
                    db::string_column("Component_", false, false),
                ],
                vec![vec![s("SvcControl"), s("TestSvc"), i(0x1 | 0x20 | 0x80), s("one[~]two"), Value::Null, s("Runtime")]],
            ));
        })
    }

    fn dword(sys: &MemSystem, name: &str) -> Option<u32> {
        sys.value(KEY, name).map(|(_, d)| u32::from_le_bytes([d[0], d[1], d[2], d[3]]))
    }

    fn string(sys: &MemSystem, name: &str) -> Option<(u32, String)> {
        sys.value(KEY, name).map(|(kind, d)| (*kind, String::from_utf8_lossy(d).into_owned()))
    }

    fn install(sys: &mut MemSystem, package: Vec<u8>) -> (u32, Session) {
        sys.files.insert("c:\\windows\\installer\\v.msi".into(), package.clone());
        let command = [("OTW_LocalPackage".to_string(), "C:\\WINDOWS\\Installer\\v.msi".to_string())];
        let mut session = Session::new(Database::open(package).unwrap(), "C:\\pkg\\test.msi", &testing::system(), &command);
        let result = run(&mut session, sys);
        (result, session)
    }

    #[test]
    fn a_service_is_recorded_where_the_manager_keeps_it_and_started() {
        let mut sys = MemSystem::default();
        let (result, session) = install(&mut sys, service_package(2, 1, false));
        assert_eq!(result, ERROR_SUCCESS, "{:#?}", session.log);
        assert_eq!((dword(&sys, "Type"), dword(&sys, "Start"), dword(&sys, "ErrorControl")), (Some(0x10), Some(2), Some(1)));
        assert_eq!(string(&sys, "ImagePath"), Some((REG_EXPAND_SZ, "\"C:\\WINDOWS\\SYSTEM\\runtime.dll\" --service".into())));
        assert_eq!(string(&sys, "DisplayName"), Some((REG_SZ, "Test Runtime Service".into())));
        assert_eq!(string(&sys, "ObjectName"), Some((REG_SZ, "LocalSystem".into())));
        assert_eq!(string(&sys, "Description"), Some((REG_SZ, "Runs the tests.".into())));
        assert_eq!(sys.value(KEY, "DependOnService"), Some(&(REG_MULTI_SZ, b"RpcSs\0\0".to_vec())));
        assert_eq!(sys.value(KEY, "DependOnGroup"), Some(&(REG_MULTI_SZ, b"NetworkProvider\0\0".to_vec())));
        assert!(sys.value(KEY, "Group").is_none());
        assert_eq!(sys.services, [("TestSvc".to_string(), ServiceControl::Start(vec!["one".into(), "two".into()]))]);
        // Removal: stopped and deleted (its events 0x20, 0x80); its
        // values go with its component.
        sys.services.clear();
        assert_eq!(uninstall(&mut sys, PRODUCT, &testing::system()), ERROR_SUCCESS);
        assert_eq!(sys.services, [("TestSvc".to_string(), ServiceControl::Stop), ("TestSvc".to_string(), ServiceControl::Delete)]);
        assert!(!products::is_installed(&mut sys, PRODUCT));
    }

    #[test]
    fn a_service_that_does_not_start_fails_the_install_and_is_taken_out() {
        let mut sys = MemSystem { service_failure: Some(1053), ..MemSystem::default() };
        let (result, session) = install(&mut sys, service_package(3, 1, false));
        assert_eq!(result, ERROR_INSTALL_FAILURE);
        assert!(session.messages.iter().any(|m| matches!(m, Message::Error(t) if t.starts_with("Service 'TestSvc' (TestSvc) failed to start"))));
        assert!(!sys.has_key(KEY));
        // One already running is started.
        let mut sys = MemSystem { service_failure: Some(1056), ..MemSystem::default() };
        assert_eq!(install(&mut sys, service_package(3, 1, false)).0, ERROR_SUCCESS);
    }

    #[test]
    fn a_failed_install_stops_the_service_it_started() {
        let mut sys = MemSystem::default();
        let (result, _) = install(&mut sys, service_package(2, 1, true));
        assert_eq!(result, ERROR_INSTALL_FAILURE);
        assert_eq!(sys.services.iter().map(|(_, c)| c.clone()).collect::<Vec<_>>(), [ServiceControl::Start(vec!["one".into(), "two".into()]), ServiceControl::Stop]);
        assert!(!sys.has_key(KEY));
    }

    #[test]
    fn a_service_that_cannot_be_installed_stops_the_install_only_when_vital() {
        // SERVICE_BOOT_START (0) is not one Windows Installer installs.
        let mut sys = MemSystem::default();
        let (result, session) = install(&mut sys, service_package(0, 1, false));
        assert_eq!(result, ERROR_SUCCESS);
        assert!(session.log.iter().any(|l| l.starts_with("Error 1923.")));
        assert!(!sys.has_key(KEY));
        let mut sys = MemSystem::default();
        assert_eq!(install(&mut sys, service_package(0, 1 | 0x8000, false)).0, ERROR_INSTALL_FAILURE);
    }

    /// Stopping or deleting a service that is not running or not there is
    /// no failure.
    #[test]
    fn a_service_that_is_not_there_needs_no_stop_or_delete() {
        let mut sys = MemSystem::default();
        assert_eq!(install(&mut sys, service_package(2, 1, false)).0, ERROR_SUCCESS);
        sys.service_failure = Some(1060);
        assert_eq!(uninstall(&mut sys, PRODUCT, &testing::system()), ERROR_SUCCESS);
        assert!(!products::is_installed(&mut sys, PRODUCT));
    }
}
