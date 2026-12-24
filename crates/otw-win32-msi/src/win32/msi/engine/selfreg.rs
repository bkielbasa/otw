//! Self-registration (#38): SelfRegModules calls `DllRegisterServer` of
//! each `SelfReg` module whose component is being installed,
//! SelfUnregModules `DllUnregisterServer` of each whose component is being
//! removed, as Microsoft documents the table.
//!
//! Windows Installer calls them outside the program that installs; OTW
//! hands each to the caller as a program to run, its own REGSVR32 (`/s`,
//! silent; `/u` to unregister), which loads the DLL in a process as wide
//! as it and exits with what the function did. A module registered is
//! unregistered again if the install fails later (a rollback step). A
//! module that fails to register stops nothing: the failure is logged as
//! Windows Installer's error 1904 ("Module ... failed to register").

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{Execution, InScript, Request, Session, Step};

/// msidbCustomActionTypeContinue: the program's exit code is not checked
/// (a module's failure is only logged, by `failed`).
const CONTINUE: u32 = 0x40;
/// A program in a folder (custom action type 34): REGSVR32 in the system
/// folder.
const PROGRAM_IN_FOLDER: u32 = 34;

/// What a DLL or program run for the session returned, `code` (not 0):
/// a module's registration's failure is logged.
pub(super) fn failed(session: &mut Session, action: &str, code: u32) {
    if matches!(action, "SelfRegModules" | "SelfUnregModules") {
        let module = session.running.as_ref().map(|script| script.data.clone()).unwrap_or_default();
        let verb = if action == "SelfRegModules" { "register" } else { "unregister" };
        session.note(format!("Error 1904. Module {module} failed to {verb} (regsvr32 exit code {code})."));
    }
}

impl Session {
    /// REGSVR32's step for `module`.
    fn regsvr32(&self, action: &str, module: &str, unregister: bool) -> Step {
        let folder = ["System64Folder", "SystemFolder"].iter().map(|name| self.prop(name)).find(|f| !f.is_empty()).unwrap_or_else(|| "C:\\WINDOWS\\SYSTEM\\".into());
        let folder = super::with_slash(&folder);
        let switches = if unregister { "/s /u" } else { "/s" };
        Step::Custom { action: action.into(), kind: PROGRAM_IN_FOLDER | CONTINUE, source: folder.clone(), target: format!("\"{folder}regsvr32.exe\" {switches} \"{module}\"") }
    }

    /// SelfRegModules (`unregister` false) or SelfUnregModules: each
    /// module's step, run before the sequence goes on.
    pub(super) fn self_reg(&mut self, unregister: bool) {
        let action = if unregister { "SelfUnregModules" } else { "SelfRegModules" };
        let wanted = if unregister { Request::Absent } else { Request::Local };
        let db = self.db.clone();
        for record in db.records("SelfReg") {
            let file = record.str("File_");
            let Some(module) = self.file_path(file) else { continue };
            let component = self.files.get().and_then(|files| files.get(file)).map(|(component, _)| component.clone()).unwrap_or_default();
            if !self.components.get(&component).is_some_and(|c| c.request == wanted) {
                continue;
            }
            // (The module is the step's CustomActionData.)
            let script = InScript {
                action: action.into(),
                execution: Execution::Deferred,
                data: module.clone(),
                product_code: self.prop("ProductCode"),
                user_sid: self.prop("UserSID"),
            };
            self.note(format!("{action}: {module}"));
            let step = self.regsvr32(action, &module, unregister);
            if !unregister {
                let undo = InScript { action: "SelfUnregModules".into(), execution: Execution::Rollback, ..script.clone() };
                let undo_step = self.regsvr32("SelfUnregModules", &module, true);
                self.rollbacks.push((undo_step, undo));
            }
            self.due.push_back((step, script));
        }
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use crate::win32::msi::{
        db::{self, Database},
        engine::*,
        testing::{self, i, s, MemSystem, PRODUCT},
    };

    /// The test package with its runtime.dll in the SelfReg table, and
    /// (`fail`) an error action after SelfRegModules.
    fn selfreg_package(fail: bool) -> Vec<u8> {
        testing::package_with(PRODUCT, "1.0", true, true, |tables, _| {
            for (name, _, rows) in tables.iter_mut() {
                match *name {
                    "InstallExecuteSequence" => {
                        rows.extend([vec![s("SelfUnregModules"), s(""), i(2200)], vec![s("SelfRegModules"), s(""), i(6000)]]);
                        if fail {
                            rows.push(vec![s("Stop"), s(""), i(6050)]);
                        }
                    }
                    "CustomAction" => rows.push(vec![s("Stop"), i(19), s(""), s("Stopped.")]),
                    _ => {}
                }
            }
            tables.push(("SelfReg", vec![db::string_column("File_", true, false), db::int_column("Cost", 2, false, true)], vec![vec![s("runtime.dll"), db::Value::Null]]));
        })
    }

    /// Run a session, answering each program it hands out with `code`:
    /// the programs' (action, folder, command line), and the result.
    fn run_programs(session: &mut Session, sys: &mut MemSystem, code: u32) -> (u32, Vec<(String, String, String)>) {
        session.begin();
        let mut programs = Vec::new();
        loop {
            let step = match session.step(sys) {
                Step::Custom { action, kind, source, target } => {
                    assert_eq!(kind & 0x3F, 34);
                    programs.push((action.clone(), source, target));
                    session.custom_done(sys, &action, code, kind & 0x40 != 0)
                }
                step => step,
            };
            if let Step::Done(result) = step {
                return (result, programs);
            }
        }
    }

    const REGSVR32: &str = "\"C:\\WINDOWS\\SYSTEM\\regsvr32.exe\"";

    #[test]
    fn modules_are_registered_after_their_files_and_unregistered_on_removal() {
        let mut sys = MemSystem::default();
        sys.files.insert("c:\\windows\\installer\\r.msi".into(), selfreg_package(false));
        let command = [("OTW_LocalPackage".to_string(), "C:\\WINDOWS\\Installer\\r.msi".to_string())];
        let mut session = Session::new(Database::open(selfreg_package(false)).unwrap(), "C:\\pkg\\test.msi", &testing::system(), &command);
        let (result, programs) = run_programs(&mut session, &mut sys, 0);
        assert_eq!(result, ERROR_SUCCESS, "{:#?}", session.log);
        let line = format!("{REGSVR32} /s \"C:\\WINDOWS\\SYSTEM\\runtime.dll\"");
        assert_eq!(programs, [("SelfRegModules".to_string(), "C:\\WINDOWS\\SYSTEM\\".to_string(), line)]);
        // The removal unregisters it while the file is still there.
        let mut removal = Session::new(Database::open(selfreg_package(false)).unwrap(), "C:\\WINDOWS\\Installer\\r.msi", &testing::system(), &[("REMOVE".into(), "ALL".into())]);
        let (result, programs) = run_programs(&mut removal, &mut sys, 0);
        assert_eq!(result, ERROR_SUCCESS, "{:#?}", removal.log);
        assert_eq!(programs.iter().map(|p| (p.0.as_str(), p.2.as_str())).collect::<Vec<_>>(), [("SelfUnregModules", format!("{REGSVR32} /s /u \"C:\\WINDOWS\\SYSTEM\\runtime.dll\"").as_str())]);
        assert!(sys.file("C:\\WINDOWS\\SYSTEM\\runtime.dll").is_none());
    }

    #[test]
    fn a_module_that_fails_to_register_is_logged_and_the_install_goes_on() {
        let mut sys = MemSystem::default();
        let mut session = Session::new(Database::open(selfreg_package(false)).unwrap(), "C:\\pkg\\test.msi", &testing::system(), &[]);
        let (result, programs) = run_programs(&mut session, &mut sys, 5);
        assert_eq!((result, programs.len()), (ERROR_SUCCESS, 1));
        assert!(session.log.iter().any(|l| l.starts_with("Error 1904. Module C:\\WINDOWS\\SYSTEM\\runtime.dll failed to register")), "{:#?}", session.log);
    }

    #[test]
    fn a_failed_install_unregisters_what_it_registered() {
        let mut sys = MemSystem::default();
        let mut session = Session::new(Database::open(selfreg_package(true)).unwrap(), "C:\\pkg\\test.msi", &testing::system(), &[]);
        let (result, programs) = run_programs(&mut session, &mut sys, 0);
        assert_eq!(result, ERROR_INSTALL_FAILURE);
        let actions: Vec<&str> = programs.iter().map(|p| p.0.as_str()).collect();
        assert_eq!(actions, ["SelfRegModules", "SelfUnregModules"]);
        assert!(programs[1].2.contains("/s /u"));
    }
}
