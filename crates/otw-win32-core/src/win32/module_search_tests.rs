//! SetDllDirectory's folder in the DLL search, and a child's from its
//! parent (#2145), as `crt2145.c` measured it on Windows (Server 2025 and
//! 2022, x64 and x86): a child imports a DLL from its parent's DLL
//! directory, answers it in GetDllDirectory and hands it on; GIMP's
//! plug-ins (`lib\gimp\3.0\plug-ins\NAME\NAME.exe`) find libgimp in
//! GIMP's `bin` so.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::find_dll;
use crate::kernel::pe::testing::pe;
use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory, LaunchOptions};

const PLUG_IN: &[u8] = b"C:\\GIMP\\lib\\gimp\\3.0\\plug-ins\\sphere\\sphere.exe";
const LIBGIMP: &str = "libgimp-3.0-0.dll";

fn found(ctx: &ApiContext) -> bool {
    find_dll(ctx, LIBGIMP, None, &mut |_| false, false).is_some()
}

fn plug_in(ctx: &ApiContext) {
    ctx.shared.borrow_mut().program_path = PLUG_IN.to_vec();
    ctx.shared.borrow_mut().current_dir = b"C:\\".to_vec();
}

fn set_dll_directory(ctx: &ApiContext, folder: &str) {
    let mut memory = Sparse::new(8);
    let text: Vec<u8> = folder.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    memory.write_bytes(0x1000, &text).unwrap();
    assert_eq!(crate::win32::smallapi::set_dll_directory(ctx, &mut memory, 0x1000, true), 1);
}

fn drive() -> std::path::PathBuf {
    let root = crate::win32::crt::TestDir::drive("dll-directory").kept();
    std::fs::create_dir_all(root.join("GIMP/bin")).unwrap();
    std::fs::create_dir_all(root.join("GIMP/lib/gimp/3.0/plug-ins/sphere")).unwrap();
    std::fs::write(root.join("GIMP/bin").join(LIBGIMP), pe(true, true, &[], &["gimp_main"])).unwrap();
    root
}

#[test]
fn a_dll_is_found_in_the_folder_set_dll_directory_names() {
    let _root = drive();
    let ctx = ApiContext::default();
    plug_in(&ctx);
    assert!(!found(&ctx), "not in the program's folder");
    set_dll_directory(&ctx, "C:\\GIMP\\bin");
    assert!(found(&ctx));
}

#[test]
fn a_child_and_its_child_search_their_parents_dll_directory() {
    let _root = drive();
    let gimp = ApiContext::default();
    gimp.shared.borrow_mut().program_path = b"C:\\GIMP\\bin\\gimp-3.2.exe".to_vec();
    set_dll_directory(&gimp, "C:\\GIMP\\bin");
    let start = |parent: &ApiContext| {
        let mut child = crate::win32::spawn::prepare(parent, PLUG_IN, b"sphere.exe", b"C:\\", LaunchOptions::default(), false);
        let ctx = ApiContext { shared: child.state(), ..ApiContext::default() };
        plug_in(&ctx);
        ctx
    };
    let child = start(&gimp);
    assert_eq!(crate::win32::smallapi::dll_directory(&child), Some("C:\\GIMP\\bin".encode_utf16().collect()));
    assert!(found(&child));
    // GLib's helper between GIMP and the plug-in hands it on.
    assert!(found(&start(&child)));
    // Set to none in the parent: a child started afterwards has none.
    let mut memory = Sparse::new(8);
    assert_eq!(crate::win32::smallapi::set_dll_directory(&gimp, &mut memory, 0, true), 1);
    assert!(!found(&start(&gimp)));
}
