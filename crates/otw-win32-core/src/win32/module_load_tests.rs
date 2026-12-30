//! The file work of a load, counted (#3046): each DLL searched for, read
//! and parsed once, and nothing answered from an old file.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::{find_dll, load_library, Bitness};
use super::{done, Dependency, Key, Load};
use crate::kernel::pe::testing::pe;
use crate::kernel::pe::PeImage;
use crate::win32::crt::TestDir;
use crate::win32::nt6::testing::Sparse;
use crate::win32::{modrefs, ApiContext, GuestMemory};

/// A 64-bit process's memory that gives each DLL a place of its own.
struct Spread {
    bytes: Sparse,
    next: u32,
}

impl GuestMemory for Spread {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.bytes.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.bytes.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.bytes.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn map_region(&mut self, _preferred: u32, _size: u32) -> Option<u32> {
        self.next += 0x10_0000;
        Some(self.next)
    }
}

const SHLWAPI: (&str, &[&str]) = ("shlwapi.dll", &["PathFileExistsA"]);

/// A process of `C:\APP`, which has A needing B and C, both needing D, and
/// all but A needing SHLWAPI (OTW's own: no file of it).
fn process() -> (TestDir, ApiContext, Spread) {
    let drive = TestDir::drive("module-load");
    std::fs::create_dir_all(drive.join("APP")).unwrap();
    let write = |name: &str, imports: &[(&str, &[&str])], export: &str| {
        std::fs::write(drive.join("APP").join(name), pe(true, true, imports, &[export])).unwrap();
    };
    write("a.dll", &[("b.dll", &["b"]), ("c.dll", &["c"])], "a");
    write("b.dll", &[("d.dll", &["d"]), SHLWAPI], "b");
    write("c.dll", &[("d.dll", &["d"]), SHLWAPI], "c");
    write("d.dll", &[SHLWAPI], "d");
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = true;
        shared.needs_nt = true;
        shared.program_path = b"C:\\APP\\app.exe".to_vec();
        shared.current_dir = b"C:\\APP".to_vec();
    }
    done();
    (drive, ctx, Spread { bytes: Sparse::new(8), next: 0x1000_0000 })
}

fn path_of(ctx: &ApiContext, handle: u32) -> Option<String> {
    ctx.modules.borrow().iter().find(|m| m.image_base == handle).map(|m| String::from_utf8_lossy(&m.path).into_owned())
}

#[test]
fn a_load_searches_reads_and_parses_each_dll_once() {
    let (_drive, ctx, mut memory) = process();
    load_library(&ctx, &mut memory, "a.dll", 0).unwrap();
    // A, B, C, D and, once, SHLWAPI, of which there is no file.
    assert_eq!(done(), [5, 4, 4]);
    assert_eq!(ctx.modules.borrow().len(), 4);
    // Loaded: found by their names, no file looked at.
    for name in ["a.dll", "D", "shlwapi.dll", "SHLWAPI"] {
        load_library(&ctx, &mut memory, name, 0).unwrap();
    }
    assert_eq!(done(), [0, 0, 0]);
}

#[test]
fn otws_own_dll_is_searched_for_again_once_nothing_holds_it() {
    let (drive, ctx, mut memory) = process();
    let own = load_library(&ctx, &mut memory, "shlwapi.dll", 0).unwrap();
    assert_eq!(done(), [1, 0, 0]);
    assert_eq!(load_library(&ctx, &mut memory, "shlwapi.dll", 0), Ok(own));
    assert_eq!(done(), [0, 0, 0]);
    // While it is loaded, a file put beside the program changes nothing.
    std::fs::write(drive.join("APP/shlwapi.dll"), pe(true, true, &[], &["PathFileExistsA"])).unwrap();
    assert_eq!(load_library(&ctx, &mut memory, "shlwapi.dll", 0), Ok(own));
    // Freed as often as loaded: the next load takes the file.
    for _ in 0..3 {
        assert!(modrefs::release(&ctx, &mut memory, own));
    }
    let file = load_library(&ctx, &mut memory, "shlwapi.dll", 0).unwrap();
    assert_eq!(path_of(&ctx, file).as_deref(), Some("C:\\APP\\shlwapi.dll"));
}

#[test]
fn otws_own_dll_goes_with_the_last_dll_that_imports_it() {
    let (_drive, ctx, mut memory) = process();
    let a = load_library(&ctx, &mut memory, "a.dll", 0).unwrap();
    assert!(modrefs::builtin_loaded(&ctx, "SHLWAPI.dll").is_some());
    assert!(modrefs::release(&ctx, &mut memory, a));
    assert!(ctx.modules.borrow().is_empty());
    assert_eq!(modrefs::builtin_loaded(&ctx, "shlwapi.dll"), None);
}

#[test]
fn a_full_path_is_searched_for_when_otws_own_is_loaded_by_that_name() {
    let (drive, ctx, mut memory) = process();
    std::fs::create_dir_all(drive.join("OTHER")).unwrap();
    // OTW's own, loaded by name, and a file of the name given by its path.
    let own = load_library(&ctx, &mut memory, "shlwapi.dll", 0).unwrap();
    std::fs::write(drive.join("OTHER/shlwapi.dll"), pe(true, true, &[], &["f"])).unwrap();
    let file = load_library(&ctx, &mut memory, "C:\\OTHER\\shlwapi.dll", 0).unwrap();
    assert_ne!(own, file);
}

#[test]
fn a_dll_replaced_or_deleted_between_two_loads_is_read_again() {
    let (drive, ctx, mut memory) = process();
    let a = load_library(&ctx, &mut memory, "a.dll", 0).unwrap();
    assert!(modrefs::release(&ctx, &mut memory, a));
    // D without the function B and C need.
    std::fs::write(drive.join("APP/d.dll"), pe(true, true, &[], &["other"])).unwrap();
    assert_eq!(load_library(&ctx, &mut memory, "a.dll", 0), Err(127));
    std::fs::remove_file(drive.join("APP/d.dll")).unwrap();
    assert_eq!(load_library(&ctx, &mut memory, "a.dll", 0), Err(126));
    assert!(ctx.modules.borrow().is_empty());
}

#[test]
fn what_a_load_keeps_is_not_used_once_its_file_has_changed() {
    let (drive, ctx, _) = process();
    let wanted = Some(Bitness { x64: true, arm64: false });
    let mut load = Load::default();
    let keep = |load: &mut Load| {
        let key = Key::of(&ctx, "d.dll", wanted, false);
        let found = find_dll(&ctx, "d.dll", wanted, &mut |_| false, false).unwrap();
        let image = std::sync::Arc::new(PeImage::parse(found.bytes.clone()).unwrap());
        load.checked([found.guest.clone()].into_iter().collect());
        load.keep(key.clone(), Dependency { found, image, own: None });
        key
    };
    let key = keep(&mut load);
    assert!(load.take(&key).is_some());
    keep(&mut load);
    // Another size: a DllMain of the load wrote it anew.
    std::fs::write(drive.join("APP/d.dll"), pe(true, true, &[], &["d", "a_longer_name_than_before"])).unwrap();
    std::fs::File::options().write(true).open(drive.join("APP/d.dll")).unwrap().set_len(0x4000).unwrap();
    assert!(load.take(&key).is_none());
    assert!(!load.is_checked(b"C:\\APP\\d.dll"));
    let key = keep(&mut load);
    std::fs::remove_file(drive.join("APP/d.dll")).unwrap();
    assert!(load.take(&key).is_none());
}
