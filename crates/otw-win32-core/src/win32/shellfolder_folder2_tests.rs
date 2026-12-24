#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::Sparse;

const PIDL: u32 = 0x1000;
const IID_AT: u32 = 0x1800;
const OUT: u32 = 0x1900;
const STRRET: u32 = 0x2000;

fn call(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    dispatch(ctx, memory, name, args).expect("a folder method").value
}

fn ptr_at(memory: &mut Sparse, at: u32) -> u32 {
    crate::win32::nt6::typeinfo::read_ptr(memory, u64::from(at)) as u32
}

/// #2003: IShellFolder2's methods follow IShellFolder's in the folder's
/// vtable, at the slots the interface gives them (13 to 19).
#[test]
fn shell_folder2_methods_follow_shell_folders_in_the_vtable() {
    let slots: Vec<&str> = METHODS.iter().filter_map(|m| m.strip_prefix("ShellFolder_")).collect();
    assert_eq!(slots.len(), 20);
    assert_eq!(slots[12], "SetNameOf");
    assert_eq!(
        &slots[13..],
        ["GetDefaultSearchGUID", "EnumSearches", "GetDefaultColumn", "GetDefaultColumnState", "GetDetailsEx", "GetDetailsOf", "MapColumnToSCID"]
    );
    for (name, count) in [("GetDefaultSearchGUID", 2), ("EnumSearches", 2), ("GetDefaultColumn", 4), ("GetDefaultColumnState", 3), ("GetDetailsEx", 4), ("GetDetailsOf", 4), ("MapColumnToSCID", 3)] {
        assert_eq!(arg_count(&format!("ShellFolder_{name}")), Some(count), "{name}");
    }
}

/// #2003: Double Commander's drive list: the desktop binds My Computer's
/// list (CSIDL_DRIVES) as IShellFolder2 (was E_INVALIDARG, and the
/// program stopped with "Error 2147942487"); that folder lists the drives,
/// a drive is a file-system folder named by its root for parsing, and the
/// detail columns are not there (E_NOTIMPL: the caller names items by
/// GetDisplayNameOf). With 4- and 8-byte pointers.
#[test]
fn the_desktop_binds_my_computer_as_shell_folder2_and_it_lists_the_drives() {
    let _drive = crate::win32::crt::TestDir::drive("folder2_2003");
    for ptr in [4u32, 8] {
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(ptr);
        let desktop = desktop(&ctx, &mut memory);
        let drives = special_items(0x11).unwrap();
        memory.write_bytes(PIDL, &[drives.as_slice(), &[0, 0]].concat()).unwrap();
        memory.write_bytes(IID_AT, &IID_ISHELLFOLDER2).unwrap();
        assert_eq!(call(&ctx, &mut memory, "ShellFolder_BindToObject", &[desktop, PIDL, 0, IID_AT, OUT]), S_OK, "{ptr}");
        let computer = ptr_at(&mut memory, OUT);
        assert_ne!(computer, 0);
        assert_ne!(computer, desktop);
        // It is IShellFolder2 and IShellFolder; not an enumerator.
        assert_eq!(call(&ctx, &mut memory, "ShellFolder_QueryInterface", &[computer, IID_AT, OUT + 0x10]), S_OK);
        assert_eq!(ptr_at(&mut memory, OUT + 0x10), computer);
        memory.write_bytes(IID_AT, &IID_IENUMIDLIST).unwrap();
        assert_eq!(call(&ctx, &mut memory, "ShellFolder_QueryInterface", &[computer, IID_AT, OUT + 0x10]), E_NOINTERFACE);
        assert_eq!(call(&ctx, &mut memory, "ShellFolder_BindToObject", &[desktop, PIDL, 0, IID_AT, OUT + 0x10]), E_NOINTERFACE);

        // EnumObjects(SHCONTF_FOLDERS | SHCONTF_STORAGE): drive C.
        assert_eq!(call(&ctx, &mut memory, "ShellFolder_EnumObjects", &[computer, 0, 0x20 | 0x800, OUT + 0x20]), S_OK);
        let enumerator = ptr_at(&mut memory, OUT + 0x20);
        assert_eq!(call(&ctx, &mut memory, "EnumIDList_Next", &[enumerator, 1, OUT + 0x30, OUT + 0x40]), S_OK);
        let drive = ptr_at(&mut memory, OUT + 0x30);
        assert_eq!(read_items(&mut memory, drive), [(ITEM_DRIVE, b"C:\\\0".to_vec())]);
        assert_eq!(call(&ctx, &mut memory, "EnumIDList_Next", &[enumerator, 1, OUT + 0x30, OUT + 0x40]), S_FALSE);

        // GetAttributesOf(1, [drive], FILESYSTEM | FOLDER in): both.
        crate::win32::nt6::typeinfo::write_ptr(&mut memory, u64::from(OUT + 0x50), u64::from(drive));
        memory.write_bytes(OUT + 0x60, &(SFGAO_FILESYSTEM | SFGAO_FOLDER).to_le_bytes()).unwrap();
        assert_eq!(call(&ctx, &mut memory, "ShellFolder_GetAttributesOf", &[computer, 1, OUT + 0x50, OUT + 0x60]), S_OK);
        assert_eq!(memory.read_u32(OUT + 0x60), Some(SFGAO_FILESYSTEM | SFGAO_FOLDER));

        // The drive's name for parsing is its root.
        assert_eq!(call(&ctx, &mut memory, "ShellFolder_GetDisplayNameOf", &[computer, drive, 0x8000, STRRET]), S_OK);
        assert_eq!(memory.read_u32(STRRET), Some(2), "STRRET_CSTR");
        assert_eq!(memory.read_bytes(STRRET + ptr, 4).unwrap(), b"C:\\\0");
        // The desktop names My Computer.
        assert_eq!(call(&ctx, &mut memory, "ShellFolder_GetDisplayNameOf", &[desktop, PIDL, 0x1, STRRET]), S_OK);
        assert_eq!(memory.read_bytes(STRRET + ptr, 12).unwrap(), b"My Computer\0");

        // No detail columns, no searches.
        assert_eq!(call(&ctx, &mut memory, "ShellFolder_GetDetailsEx", &[computer, drive, 0x3000, 0x3100]), E_NOTIMPL);
        crate::win32::nt6::typeinfo::write_ptr(&mut memory, u64::from(OUT + 0x70), 0x1234);
        assert_eq!(call(&ctx, &mut memory, "ShellFolder_EnumSearches", &[computer, OUT + 0x70]), E_NOTIMPL);
        assert_eq!(ptr_at(&mut memory, OUT + 0x70), 0, "no enumerator");

        // A folder of drive C binds below it, as IShellFolder2 too.
        memory.write_bytes(IID_AT, &IID_ISHELLFOLDER2).unwrap();
        assert_eq!(call(&ctx, &mut memory, "ShellFolder_BindToObject", &[computer, drive, 0, IID_AT, OUT + 0x80]), S_OK);
        let root = ptr_at(&mut memory, OUT + 0x80);
        assert_eq!(ctx.shared.borrow().shell_folders[&root].path, "C:\\");
    }
}
