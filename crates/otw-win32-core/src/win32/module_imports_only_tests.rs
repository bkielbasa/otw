//! icuin.dll is there for the programs that import it, not for a search at
//! run time (#2877): .NET looks for icu.dll, then icuuc.dll and icuin.dll
//! (`pal_icushim.c`), and takes the two for the whole of ICU.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::load_library;
use crate::kernel::iat::IatEntry;
use crate::kernel::pe::testing::pe;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::crt::TestDir;
use crate::win32::nt6::testing::Sparse;
use crate::win32::{sysaddr, ApiContext, GuestMemory, ImportName};

const NAME: u32 = 0x1000;
/// `LOAD_LIBRARY_SEARCH_SYSTEM32`, what .NET loads ICU with.
const SEARCH_SYSTEM32: u64 = 0x800;
const NOT_FOUND: u32 = 126;
const PATHS: [&str; 4] =
    ["icuin.dll", "ICUIN", "C:\\Windows\\System32\\icuin.dll", "C:\\WINDOWS\\SYSTEM32\\ICUIN.DLL"];

/// A process's memory that gives each DLL a place of its own.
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
        self.bytes.ptr_size()
    }
    fn map_region(&mut self, _preferred: u32, _size: u32) -> Option<u32> {
        self.next += 0x10_0000;
        Some(self.next)
    }
}

fn process(tag: &str, x64: bool) -> (TestDir, ApiContext, Spread) {
    let drive = TestDir::drive(tag);
    std::fs::create_dir_all(drive.join("APP")).unwrap();
    std::fs::create_dir_all(drive.join("WINDOWS").join("SYSTEM32")).unwrap();
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = x64;
        shared.needs_nt = true;
        shared.program_path = b"C:\\APP\\app.exe".to_vec();
        shared.current_dir = b"C:\\APP".to_vec();
    }
    (drive, ctx, Spread { bytes: Sparse::new(if x64 { 8 } else { 4 }), next: 0x1000_0000 })
}

fn kernel32(ctx: &ApiContext, memory: &mut Spread, name: &str, args: &[u64]) -> u64 {
    let args = Args::new(args.to_vec(), memory.ptr_size() == 8);
    let done = SystemCalls::call(ctx, memory, "KERNEL32.dll", &ImportName::ByName(name.into()), &args, 0)
        .unwrap_or_else(|| panic!("{name} not answered"));
    done.wide.unwrap_or(u64::from(done.value))
}

/// (LoadLibraryExA's answer, GetModuleHandleA's; the W functions come to
/// these).
fn asked(ctx: &ApiContext, memory: &mut Spread, dll: &str) -> (u64, u64) {
    memory.write_bytes(NAME, &[dll.as_bytes(), &[0]].concat()).unwrap();
    let handle = kernel32(ctx, memory, "GetModuleHandleA", &[NAME.into()]);
    (kernel32(ctx, memory, "LoadLibraryExA", &[NAME.into(), 0, SEARCH_SYSTEM32]), handle)
}

#[test]
fn a_search_at_run_time_finds_no_icuin() {
    for x64 in [false, true] {
        let (drive, ctx, mut memory) = process("icuin-search", x64);
        // .NET's order: no icu.dll, icuuc.dll, no icuin.dll.
        assert_eq!(asked(&ctx, &mut memory, "icu.dll").0, 0);
        assert_ne!(asked(&ctx, &mut memory, "icuuc.dll").0, 0);
        for dll in PATHS {
            assert_eq!(asked(&ctx, &mut memory, dll), (0, 0), "{dll} x64={x64}");
            assert_eq!(load_library(&ctx, &mut memory, dll, 0), Err(NOT_FOUND), "{dll} x64={x64}");
        }
        // Nor where the drive has OTW's own file of it to be read.
        crate::win32::system_files::provide(&ctx, b"C:\\WINDOWS\\SYSTEM32\\icuin.dll");
        for dll in PATHS {
            assert_eq!(asked(&ctx, &mut memory, dll).0, 0, "{dll} x64={x64}");
        }
        drop(drive);
    }
}

#[test]
fn a_program_that_imports_icuin_finds_it_by_name() {
    for x64 in [false, true] {
        let (_drive, ctx, mut memory) = process("icuin-imported", x64);
        ctx.shared.borrow_mut().sysaddr.imports.push(IatEntry {
            dll: "ICUIN.dll".into(),
            name: ImportName::ByName("ucal_open".into()),
            slot_va: 0x2000,
            thunk_va: 0x3000,
        });
        sysaddr::note_thunks(&ctx);
        for dll in PATHS {
            let (loaded, handle) = asked(&ctx, &mut memory, dll);
            assert!(loaded != 0 && handle == loaded, "{dll} x64={x64}: {loaded:#x} {handle:#x}");
        }
    }
}

#[test]
fn a_loaded_dll_that_imports_icuin_brings_it_while_it_is_loaded() {
    let (drive, ctx, mut memory) = process("icuin-plugin", false);
    let plugin = pe(false, true, &[("icuin.dll", &["ucal_open"])], &["f"]);
    std::fs::write(drive.join("APP").join("plugin.dll"), plugin).unwrap();
    let loaded = load_library(&ctx, &mut memory, "plugin.dll", 0).unwrap();
    for dll in PATHS {
        let (found, handle) = asked(&ctx, &mut memory, dll);
        assert!(found != 0 && handle == found, "{dll}: {found:#x} {handle:#x}");
        assert_eq!(kernel32(&ctx, &mut memory, "FreeLibrary", &[found]), 1);
    }
    assert_eq!(kernel32(&ctx, &mut memory, "FreeLibrary", &[loaded.into()]), 1);
    assert_eq!(asked(&ctx, &mut memory, "icuin.dll"), (0, 0));
}

#[test]
fn a_programs_own_icuin_loads() {
    let (drive, ctx, mut memory) = process("icuin-own", false);
    std::fs::write(drive.join("APP").join("icuin.dll"), pe(false, true, &[], &["ucal_open"])).unwrap();
    let loaded = load_library(&ctx, &mut memory, "icuin.dll", 0).unwrap();
    assert!(ctx.modules.borrow().iter().any(|m| m.image_base == loaded));
}
