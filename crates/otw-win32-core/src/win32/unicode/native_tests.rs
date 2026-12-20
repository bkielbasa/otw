//! Tests of the native W functions and the wrappers.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

/// #483: a 32-bit program under WOW64 is told the (x86) program files
/// folders (CSIDL_PROGRAM_FILES, CSIDL_PROGRAM_FILES_COMMON); a 64-bit
/// program and a Windows 95 one the plain ones; the X86 ones are the
/// same for all.
#[test]
fn a_wow64_programs_program_files_folder_is_the_x86_one() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().needs_nt = true;
    assert_eq!(special_folder(&ctx, 0x26).as_deref(), Some("C:\\Program Files (x86)"));
    assert_eq!(special_folder(&ctx, 0x8026).as_deref(), Some("C:\\Program Files (x86)"), "CSIDL_FLAG_CREATE");
    assert_eq!(special_folder(&ctx, 0x2B).as_deref(), Some("C:\\Program Files (x86)\\Common Files"));
    assert_eq!(special_folder(&ctx, 0x2A).as_deref(), Some("C:\\Program Files (x86)"));
    assert_eq!(crate::win32::program_files(&ctx), "C:\\Program Files (x86)");
    let x64 = ApiContext::default();
    x64.shared.borrow_mut().x64 = true;
    x64.shared.borrow_mut().needs_nt = true;
    assert_eq!(special_folder(&x64, 0x26).as_deref(), Some("C:\\Program Files"));
    assert_eq!(special_folder(&x64, 0x2B).as_deref(), Some("C:\\Program Files\\Common Files"));
    assert_eq!(special_folder(&x64, 0x2A).as_deref(), Some("C:\\Program Files (x86)"));
    let windows_95 = ApiContext::default();
    assert_eq!(special_folder(&windows_95, 0x26).as_deref(), Some("C:\\Program Files"));
    assert_eq!(crate::win32::program_files(&windows_95), "C:\\Program Files");
}

struct Flat(Vec<u8>);
impl GuestMemory for Flat {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.0.get(va as usize..va as usize + len).map(<[u8]>::to_vec)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.0.get_mut(va as usize..va as usize + bytes.len())?.copy_from_slice(bytes);
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn ptr_size(&self) -> u32 {
        4
    }
    fn current_thread(&self) -> u32 {
        1
    }
    fn current_tib(&self) -> u32 {
        0
    }
}

#[test]
fn a_w_function_given_a_count_of_gigabytes_copies_only_what_the_text_needs() {
    // GetCurrentDirectoryW(0x7FFFFFFF, buffer) (#348): the ANSI copy
    // made for it had room for the count, 2 GiB of OTW's heap; and a
    // count of 0xFFFFFFFF overflowed. Windows writes the directory.
    let ctx = ApiContext::default();
    for count in [0x7FFF_FFFF, 0xFFFF_FFFF] {
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        let length = dispatch(&ctx, &mut memory, "KERNEL32.dll", "GetCurrentDirectoryW", &[count, 0x5000], 0).unwrap().value;
        assert!(length > 0, "{count:#x}");
        let text = read_wstr(&mut memory, 0x5000);
        assert_eq!(text.len() as u32, length);
        assert_eq!(text.get(1), Some(&(b':' as u16)), "{}", String::from_utf16_lossy(&text));
    }
}

#[test]
fn logical_drive_strings_wide() {
    if crate::win32::crt::drive_d_root().is_some() {
        return;
    }
    let ctx = ApiContext::default();
    let mut m = Flat(vec![0xAA; 0x200]);
    let call = |m: &mut Flat, length: u32| native(&ctx, m, "KERNEL32.dll", "GetLogicalDriveStringsW", &[length, 0x100], 2, 0).unwrap().value;
    // Too small: what is needed, nothing written.
    assert_eq!(call(&mut m, 2), 5);
    assert_eq!(m.0[0x100], 0xAA);
    assert_eq!(call(&mut m, 5), 4);
    let units: Vec<u16> = m.0[0x100..0x10A].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    assert_eq!(units, "C:\\\0\0".encode_utf16().collect::<Vec<_>>());
}

#[test]
fn paths_with_spaces_are_quoted_and_unquoted() {
    let ctx = ApiContext::default();
    let mut m = Flat(vec![0; 0x400]);
    let put = |m: &mut Flat, text: &str| {
        let units: Vec<u8> = text.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
        let _ = m.write_bytes(0x100, &units);
    };
    let read = |m: &mut Flat| String::from_utf16_lossy(&read_wstr(m, 0x100));
    let call = |m: &mut Flat, name: &str| native(&ctx, m, "SHLWAPI.dll", name, &[0x100], 1, 0).unwrap().value;
    // What Mozilla's maintenance service makes its ImagePath with.
    put(&mut m, r"C:\Program Files\Mozilla Maintenance Service\maintenanceservice.exe");
    assert_eq!(call(&mut m, "PathQuoteSpacesW"), 1);
    assert_eq!(read(&mut m), r#""C:\Program Files\Mozilla Maintenance Service\maintenanceservice.exe""#);
    assert_eq!(call(&mut m, "PathUnquoteSpacesW"), 1);
    assert_eq!(read(&mut m), r"C:\Program Files\Mozilla Maintenance Service\maintenanceservice.exe");
    put(&mut m, r"C:\WINDOWS\notepad.exe");
    assert_eq!(call(&mut m, "PathQuoteSpacesW"), 0);
    assert_eq!(read(&mut m), r"C:\WINDOWS\notepad.exe");
    assert_eq!(call(&mut m, "PathUnquoteSpacesW"), 0);
}

#[test]
fn temporary_file_names_in_utf16() {
    assert_eq!(arg_count("KERNEL32.dll", "GetTempFileNameW"), Some(4));
    // (Its own: the name is given back whole, #706.)
    assert!(matches!(plan("GetTempFileNameW"), Some(Plan::Native(4))));
}

#[test]
fn functions_7zip_file_manager_needs() {
    let ctx = ApiContext::default();
    let mut m = Flat(vec![0; 0x200]);
    let call = |m: &mut Flat, name: &str, args: &[u32]| native(&ctx, m, "KERNEL32.dll", name, args, args.len(), 0).unwrap().value;
    // Directories are not watched: the program refreshes itself.
    assert_eq!(call(&mut m, "FindFirstChangeNotificationW", &[0x100, 0, 1]), u32::MAX);
    assert_eq!(call(&mut m, "FindCloseChangeNotification", &[u32::MAX]), 1);
    assert_eq!(call(&mut m, "SetPriorityClass", &[u32::MAX, 0x80]), 1);
    let path: Vec<u8> = "C:\\no such file.7z".encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
    let _ = m.write_bytes(0x100, &path);
    assert_eq!(call(&mut m, "GetCompressedFileSizeW", &[0x100, 0]), u32::MAX);
}

#[test]
fn every_wrapper_has_an_a_function() {
    // The Wrap plans must point at implemented A functions.
    let names = [
        "CreateFileW", "DeleteFileW", "CreateDirectoryW", "SetCurrentDirectoryW", "GetCurrentDirectoryW", "GetDriveTypeW",
        "GetVolumeInformationW", "OutputDebugStringW",
        "GlobalAddAtomW", "GlobalFindAtomW", "LoadLibraryW",
        "LoadLibraryExW", "GetTempPathW", "GetModuleFileNameW", "GetModuleHandleW", "MoveFileExW", "FindResourceW",
        "GetDateFormatW", "GetSystemDirectoryW", "GetWindowsDirectoryW", "CreateWindowExW", "SetWindowTextW",
        "GetWindowTextW", "GetWindowTextLengthW", "GetClassNameW", "SetDlgItemTextW", "GetDlgItemTextW", "SetPropW",
        "GetPropW", "RemovePropW", "UnregisterClassW", "RegisterWindowMessageW", "FindWindowW", "WinHelpW",
        "LoadIconW", "LoadCursorW", "LoadBitmapW", "DrawTextW", "DrawTextExW", "TabbedTextOutW",
        "GetTabbedTextExtentW", "GetMessageW", "PeekMessageW", "DispatchMessageW", "PostMessageW", "IsDialogMessageW", "GetWindowLongW",
        "TextOutW", "GetTextExtentPoint32W", "CreateDCW",
    ];
    let dll_of = |name: &str| {
        if ["TextOutW", "GetTextExtentPoint32W", "CreateDCW"].contains(&name) {
            "GDI32.dll"
        } else if name.starts_with("Get") && ["GetMessageW", "GetWindowTextW", "GetWindowTextLengthW", "GetClassNameW", "GetDlgItemTextW", "GetPropW", "GetWindowLongW"].contains(&name)
            || ["CreateWindowExW", "SetWindowTextW", "SetDlgItemTextW", "SetPropW", "RemovePropW", "UnregisterClassW", "RegisterWindowMessageW", "MessageBoxW", "FindWindowW", "WinHelpW", "LoadIconW", "LoadCursorW", "LoadBitmapW", "LoadStringW", "DrawTextW", "DrawTextExW", "TabbedTextOutW", "GetTabbedTextExtentW", "PeekMessageW", "DispatchMessageW", "PostMessageW", "IsDialogMessageW"].contains(&name)
        {
            "USER32.dll"
        } else {
            "KERNEL32.dll"
        }
    };
    let missing: Vec<&str> = names.iter().copied().filter(|name| arg_count(dll_of(name), name).is_none()).collect();
    assert!(missing.is_empty(), "W wrappers without an A function: {missing:?}");
}
