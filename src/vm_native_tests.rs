//! The native DLL overrides at a program's start (#2124), with OTW's own
//! made-up DLLs only.

use super::*;
use crate::{
    kernel::pe::testing::pe,
    win32::{crt::TestDir, native_dlls},
};

/// A 64-bit program importing InitCommonControlsEx of comctl32.
fn program() -> Vec<u8> {
    pe(true, false, &[("KERNEL32.dll", &["Sleep"]), ("COMCTL32.dll", &["InitCommonControlsEx"])], &[])
}

/// The program's IAT slot for InitCommonControlsEx.
fn slot(image: &PeImage) -> u32 {
    let import = image.imports.iter().find(|import| import.dll == "COMCTL32.dll").unwrap();
    image.image_base + import.first_thunk_rva
}

#[test]
fn a_programs_import_of_a_named_dll_binds_to_the_native_file_only_in_the_mode() {
    let drive = TestDir::drive("natives-start").kept();
    let host = drive.join("App/App.exe");
    fs::create_dir_all(host.parent().unwrap()).unwrap();
    fs::write(&host, program()).unwrap();
    let image = PeImage::parse(program()).unwrap();

    // Off: OTW's own comctl32 answers (an IAT thunk).
    assert!(companion_modules(&host, &image).is_empty());
    let vm = Vm::with_modules(vec![("App.exe".into(), image.clone())]).unwrap();
    let thunk = vm.read_u32(slot(&image)).unwrap();
    assert!(vm.iat().entries.iter().any(|e| e.dll == "COMCTL32.dll" && e.name.as_str() == Some("InitCommonControlsEx") && e.thunk_va == thunk));
    assert!(vm.note_native_dlls().is_empty());

    // On: the developer's comctl32 (the width's own: the program asks for
    // no Common Controls 6), whose imports are OTW's.
    let natives = TestDir::new("natives-start-folder").kept();
    let comctl32 = pe(true, true, &[("KERNEL32.dll", &["Sleep", "Otw2124NoSuchFunction"])], &["InitCommonControlsEx"]);
    fs::create_dir_all(natives.join("x64/sxs")).unwrap();
    fs::write(natives.join("x64/comctl32.dll"), &comctl32).unwrap();
    fs::write(natives.join("x64/sxs/comctl32.dll"), &comctl32).unwrap();
    let (natives, _) = native_dlls::parse(Some(natives), Some("comctl32"));
    let natives = natives.unwrap();
    let dir = natives.dir.clone();
    let _on = native_dlls::for_this_thread(natives);
    let found = companion_modules(&host, &image);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].1, dir.join("x64/comctl32.dll"));
    assert_eq!(native_dlls::guest_path_of(&found[0].1).as_deref(), Some(b"C:\\WINDOWS\\SYSTEM32\\comctl32.dll".as_slice()));
    let mut inputs = vec![("App.exe".to_owned(), image.clone())];
    inputs.extend(found.into_iter().map(|(name, _, bytes)| (name, PeImage::parse(bytes).unwrap())));
    assert_eq!(check_imports(&inputs), Ok(()), "what OTW lacks does not stop it starting");
    let vm = Vm::with_modules(inputs).unwrap();
    let native = vm.modules().iter().find(|m| m.name == "comctl32.dll").unwrap().image.image_base;
    assert_eq!(vm.read_u32(slot(&image)), Some(native + 0x1000), "the file's InitCommonControlsEx");
    let noted = vm.note_native_dlls();
    assert_eq!(noted.len(), 1);
    assert_eq!(noted[0].missing, ["KERNEL32.dll!Otw2124NoSuchFunction"]);
}
