//! Tests of REGEDIT4 files.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

#[test]
fn regedit_files_round_trip() {
    let mut root = Key::default();
    let path = split("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\CLSID\\{1}\\InprocServer32");
    root.create(&path);
    let key = root.find_mut(&path).unwrap();
    key.set_value("", REG_SZ, sz(b"C:\\WINDOWS\\SYSTEM\\A \"B\".DLL"));
    key.set_value("ThreadingModel", REG_SZ, sz(b"Apartment"));
    key.set_value("Flags", 4, 0x1234u32.to_le_bytes().to_vec());
    key.set_value("Raw", 3, vec![1, 2, 0xFF]);
    key.set_value("Path", REG_EXPAND_SZ, sz(b"%windir%"));
    let text = format(&root);
    assert!(text.contains("@=\"C:\\\\WINDOWS\\\\SYSTEM\\\\A \\\"B\\\".DLL\""));
    assert!(text.contains("\"Flags\"=dword:00001234"));
    assert_eq!(parse(&text), root);
}
