//! Programs that import DLLs of private side-by-side assemblies (#2653),
//! as `sxs2653.c` measured them on Windows: which DLL each starts with, or
//! what it fails with. Blender keeps its DLLs in `blender.shared` and
//! `blender.crt` so.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::crt::TestDir;
use crate::win32::sxs::{self, testing::{cases, Folder}};

/// What the program at `host` starts with as leaf.dll, or the error, as
/// the probe says it.
fn started(root: &Path, host: &Path) -> String {
    let bytes = fs::read(host).unwrap();
    let image = PeImage::parse(bytes.clone()).unwrap();
    if let Some(error) = sxs::refused(&bytes, image.is64, host) {
        assert!(start_modules(host, &image, None).is_err());
        return format!("CreateProcess {error}");
    }
    let status = |error: StartError| match error {
        StartError::Missing(missing) => format!("status {:08X}", missing.status()),
        StartError::Conflicting(error) | StartError::NoMemory(error) | StartError::Other(error) => error,
    };
    let modules = match start_modules(host, &image, None) {
        Ok(modules) => modules,
        Err(error) => return status(error),
    };
    let mut inputs = vec![("imp.exe".to_string(), image)];
    inputs.extend(modules.iter().map(|module| (module.name.clone(), module.image.clone().unwrap())));
    if let Err(error) = check_imports(&inputs) {
        return status(error);
    }
    let leaf = modules.iter().find(|module| module.name == "leaf.dll").expect("imported");
    let path = leaf.host.strip_prefix(root).unwrap().to_string_lossy().replace('/', "\\");
    // (Where the assembly's files are, or beside the program.)
    assert!(leaf.private || path == "app\\leaf.dll", "{path}");
    format!("~\\{path}")
}

#[test]
fn a_programs_imports_come_from_its_assemblies() {
    let drive = TestDir::drive("vm-sxs");
    let mut wrong = Vec::new();
    for is64 in [true, false] {
        for (name, case) in cases() {
            let root = drive.join(format!("{is64}/{name}"));
            let mut folder = Folder::new(&root, is64);
            for line in case {
                if folder.take(&line) || line[1] == "dyn" {
                    continue;
                }
                let said = started(&root, &folder.host(&format!("app\\{}.exe", line[1])));
                if said != line[2] {
                    wrong.push(format!("{name} {is64}: {said}, not {}", line[2]));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_started_program_has_its_assemblys_dll_as_a_module_of_its_own() {
    let drive = TestDir::drive("vm-sxs-start");
    for is64 in [true, false] {
        let mut folder = Folder::new(&drive.join(is64.to_string()), is64);
        folder.text("app\\imp.exe.manifest", "[needs x]");
        let path = format!("C:\\{is64}\\app\\imp.exe");
        let start = || Vm::from_drive(path.as_bytes(), b"imp.exe", Rc::new(RefCell::new(SharedState::default())));
        assert_eq!(start().err(), Some(StartError::Missing(win32::dlls::Missing::SideBySide)));
        folder.take(&["asm", "app", "x"]);
        folder.leaf("app\\leaf.dll");
        let vm = start().unwrap();
        let modules = vm.api_context().modules.borrow();
        let leaf = modules.iter().find(|module| module.name.eq_ignore_ascii_case("leaf.dll")).unwrap();
        assert!(leaf.private);
        assert_eq!(String::from_utf8_lossy(&leaf.path), format!("C:\\{is64}\\app\\asm.x\\leaf.dll"));
        // And found by its name from then on.
        assert_eq!(sxs::dll(vm.api_context(), 1, "leaf").as_deref(), Some(format!("C:\\{is64}\\app\\asm.x\\leaf.dll").as_str()));
    }
}
