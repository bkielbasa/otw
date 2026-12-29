//! OTW's own files of the DLLs it provides (`win32::system_files`, #2349)
//! are not loaded with a program (#2891). A search of `System32\*.dll`
//! writes them all; the next program that imported WS2_32 or DWRITE got
//! the file, whose functions do nothing: darktable's second start ended
//! as WSAStartup failed.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::{testing::pe, IMAGE_FILE_MACHINE_AMD64, IMAGE_FILE_MACHINE_I386};
use crate::win32::system_files;

const PROGRAM: &str = "App/app.exe";

/// A drive C: of the test's own, removed after it.
struct Drive(PathBuf);

impl Drop for Drive {
    fn drop(&mut self) {
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// OTW's own file of `dll`.
fn own(dll: &str, is64: bool) -> Vec<u8> {
    let machine = if is64 { IMAGE_FILE_MACHINE_AMD64 } else { IMAGE_FILE_MACHINE_I386 };
    let file = system_files::image(dll, machine, &[], &[], &[]);
    // (The loader could take it: it is a DLL of the program's kind.)
    let parsed = PeImage::parse(file.clone()).unwrap();
    assert_eq!((parsed.is64, parsed.machine), (is64, machine));
    file
}

/// The program imports WS2_32 itself and through its own DLL, and DWRITE.
fn drive(tag: &str, is64: bool, files: &[(&str, Vec<u8>)]) -> Drive {
    let root = std::env::temp_dir().join(format!("otw-own-files-{tag}-{is64}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let sockets = ("WS2_32.dll", &["WSAStartup"][..]);
    let program: [(&str, &[&str]); 3] = [sockets, ("DWrite.dll", &["DWriteCreateFactory"]), ("helper.dll", &["help"])];
    let mut all = vec![(PROGRAM, pe(is64, false, &program, &[])), ("App/helper.dll", pe(is64, true, &[sockets], &["help"]))];
    all.extend_from_slice(files);
    for (path, bytes) in all {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = Some(root.clone()));
    Drive(root)
}

/// The DLLs loaded with the program, each with its folder.
fn loaded_with_the_program(drive: &Drive) -> Vec<String> {
    let program = drive.0.join(PROGRAM);
    let image = PeImage::parse(fs::read(&program).unwrap()).unwrap();
    let folder = |host: &Path| host.parent().unwrap().file_name().unwrap().to_string_lossy().into_owned();
    companion_modules(&program, &image).into_iter().map(|(name, host, _)| format!("{}/{name}", folder(&host))).collect()
}

#[test]
fn otws_own_files_in_a_system_folder_are_not_loaded_with_a_program() {
    for is64 in [false, true] {
        for folder in ["WINDOWS/SYSTEM", "WINDOWS/SYSTEM32"] {
            let (sockets, text) = (format!("{folder}/ws2_32.dll"), format!("{folder}/dwrite.dll"));
            let files = [(sockets.as_str(), own("ws2_32.dll", is64)), (text.as_str(), own("dwrite.dll", is64))];
            let drive = drive(&folder.replace('/', "-"), is64, &files);
            assert_eq!(loaded_with_the_program(&drive), ["App/helper.dll"], "{folder} 64-bit {is64}");
        }
    }
}

#[test]
fn past_otws_own_file_an_installed_one_is_found() {
    // As LoadLibrary goes on past it (`module::read_dll`).
    for is64 in [false, true] {
        let installed = pe(is64, true, &[], &["DWriteCreateFactory"]);
        let drive = drive("past", is64, &[("App/dwrite.dll", own("dwrite.dll", is64)), ("WINDOWS/SYSTEM/dwrite.dll", installed)]);
        assert_eq!(loaded_with_the_program(&drive), ["SYSTEM/dwrite.dll", "App/helper.dll"], "64-bit {is64}");
    }
}
