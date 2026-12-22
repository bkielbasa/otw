//! A loaded image's pages get their sections' rights (#1433): the test
//! memory keeps what `set_page_access` gives and refuses the program's
//! write a read-only page would fault on (`program_write`), while OTW's
//! own writes go on, as the kernel's and Unicorn's do (their own tests:
//! `otw_kernel::page_rights`, `space::tests`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::memory::GuestMemory as _;
use crate::win32::gdi::dib_view_tests::Views as Memory;

const BASE: u32 = 0x1000_0000;
const CODE: u32 = 0x6000_0020; // code, execute, read
const RDATA: u32 = 0x4000_0040; // initialised data, read
const DATA: u32 = 0xC000_0040; // initialised data, read, write
const RWX: u32 = 0xE000_0060;

/// Lay out at BASE the headers of an image (PE32+ for `x64`) of
/// `sections` (RVA, virtual size, characteristics), SizeOfImage `size`.
fn lay_out(memory: &mut Memory, x64: bool, sections: &[(u32, u32, u32)], size: u32) -> crate::win32::LoadedModule {
    let pe = BASE + 0x80;
    memory.write_bytes(BASE, b"MZ").unwrap();
    memory.write_u32(BASE + 0x3C, 0x80).unwrap();
    memory.write_bytes(pe, b"PE\0\0").unwrap();
    memory.write_bytes(pe + 6, &(sections.len() as u16).to_le_bytes()).unwrap();
    let optional = if x64 { 0xF0u16 } else { 0xE0 };
    memory.write_bytes(pe + 20, &optional.to_le_bytes()).unwrap();
    let table = pe + 24 + u32::from(optional);
    for (index, &(rva, virtual_size, flags)) in sections.iter().enumerate() {
        let header = table + index as u32 * 40;
        memory.write_bytes(header, b".sect\0\0\0").unwrap();
        memory.write_u32(header + 8, virtual_size).unwrap();
        memory.write_u32(header + 12, rva).unwrap();
        memory.write_u32(header + 16, virtual_size.next_multiple_of(0x200)).unwrap();
        memory.write_u32(header + 36, flags).unwrap();
    }
    crate::win32::LoadedModule { name: "TEST.dll".into(), image_base: BASE, size, ..Default::default() }
}

/// The protection VirtualQuery says a page of a loaded image has (its
/// answer for a mapped image page, `vmem::query`).
fn said(ctx: &ApiContext, memory: &mut Memory, at: u32) -> u32 {
    crate::win32::vmem::image_protection(ctx, memory, at & !0xFFF).unwrap()
}

fn loaded(x64: bool, sections: &[(u32, u32, u32)], size: u32) -> (ApiContext, Memory) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = x64;
    let mut memory = Memory::new(if x64 { 8 } else { 4 });
    let module = lay_out(&mut memory, x64, sections, size);
    ctx.modules.borrow_mut().push(module);
    (ctx, memory)
}

/// Each page's protection by the sections on it; the headers and a gap
/// between sections read-only; a page two sections share (512-byte
/// section alignment) the more of their rights.
#[test]
fn a_page_has_the_protection_of_the_sections_on_it_the_most_where_they_share_it() {
    let sections = [
        Section { start: 0x1000, end: 0x2800, flags: CODE },
        Section { start: 0x3000, end: 0x3100, flags: RDATA },
        Section { start: 0x5000, end: 0x6000, flags: DATA },
        Section { start: 0x6000, end: 0x6010, flags: RWX },
    ];
    let expected = [(0x0000, 0x02), (0x1000, 0x20), (0x2FFF, 0x20), (0x3000, 0x02), (0x4000, 0x02), (0x5000, 0x04), (0x6000, 0x40), (0x7000, 0x02)];
    for (rva, protect) in expected {
        assert_eq!(page_protection(&sections, rva), protect, "{rva:#x}");
    }
    // Old linkers' 512-byte alignment: the headers, code and data on one
    // page; the next page holds data and read-only data.
    let packed = [
        Section { start: 0x200, end: 0x400, flags: CODE },
        Section { start: 0x400, end: 0x1200, flags: DATA },
        Section { start: 0x1200, end: 0x1400, flags: RDATA },
    ];
    assert_eq!(page_protection(&packed, 0), 0x40, "code and data share the first page: written and run");
    assert_eq!(page_protection(&packed, 0x1000), 0x04);
    assert_eq!(page_protection(&[Section { start: 0x200, end: 0x400, flags: RDATA }], 0), 0x02);
}

/// After the loader: the headers, code and read-only data fault on the
/// program's write, its data does not; VirtualQuery says what the rights
/// are; OTW still writes there (an import bound late). PE32 and PE32+.
#[test]
fn a_loaded_images_headers_code_and_read_only_data_fault_on_the_programs_write() {
    for x64 in [false, true] {
        let sections = [(0x1000, 0x1800, CODE), (0x3000, 0x100, RDATA), (0x4000, 0x1000, DATA), (0x5000, 0x10, RWX)];
        let (ctx, mut memory) = loaded(x64, &sections, 0x6000);
        give_rights(&ctx, &mut memory, BASE);
        for (rva, protect, writes) in [
            (0x40, 0x02, false),
            (0x1004, 0x20, false),
            (0x2FFC, 0x20, false),
            (0x3004, 0x02, false),
            (0x4004, 0x04, true),
            (0x5004, 0x40, true),
        ] {
            let at = BASE + rva;
            assert_eq!(memory.program_write(at, &[1]), writes, "x64 {x64}: the program's write at {rva:#x}");
            assert_eq!(said(&ctx, &mut memory, at), protect, "x64 {x64}: VirtualQuery at {rva:#x}");
        }
        // OTW's own write (an import slot bound by GetProcAddress's
        // caller, WriteProcessMemory) is not the program's.
        memory.write_u32(BASE + 0x3004, 0x1234_5678).unwrap();
        assert_eq!(memory.read_u32(BASE + 0x3004), Some(0x1234_5678));
        // Memory past the image is not its.
        assert_eq!(memory.access_at(BASE + 0x6000), PageAccess::ReadWrite);
    }
}

/// The program's VirtualProtect of its code (a hook, a packer, hot
/// patching): written once made writable, faulting again once made
/// read-execute again; VirtualQuery agrees, and the rights given again
/// (another LoadLibrary's start) keep what VirtualProtect made.
#[test]
fn virtual_protect_of_image_code_lets_the_program_write_it_and_takes_it_back() {
    for x64 in [false, true] {
        let (ctx, mut memory) = loaded(x64, &[(0x1000, 0x2000, CODE), (0x3000, 0x1000, DATA)], 0x4000);
        give_rights(&ctx, &mut memory, BASE);
        let at = BASE + 0x1010;
        assert!(!memory.program_write(at, &[0xCC]));
        assert_eq!(crate::win32::vmem::virtual_protect(&ctx, &mut memory, at, 5, 0x40), Ok(0x20));
        assert!(memory.program_write(at, &[0xE9, 1, 2, 3, 4]), "x64 {x64}");
        assert!(!memory.program_write(BASE + 0x2000, &[1]), "the next page keeps its rights");
        assert_eq!(said(&ctx, &mut memory, at), 0x40);
        give_rights(&ctx, &mut memory, BASE);
        assert!(memory.program_write(at, &[0x90]), "VirtualProtect's protection stays");
        assert_eq!(crate::win32::vmem::virtual_protect(&ctx, &mut memory, at, 5, 0x20), Ok(0x40));
        assert!(!memory.program_write(at, &[0x90]));
        assert_eq!(memory.read_bytes(at, 1).unwrap(), [0x90]);
        // Data made read-only, and no-access.
        assert_eq!(crate::win32::vmem::virtual_protect(&ctx, &mut memory, BASE + 0x3000, 0x1000, 0x02), Ok(0x04));
        assert!(!memory.program_write(BASE + 0x3000, &[1]));
        assert_eq!(crate::win32::vmem::virtual_protect(&ctx, &mut memory, BASE + 0x3000, 0x1000, 0x01), Ok(0x02));
        assert_eq!(memory.access_at(BASE + 0x3000), PageAccess::NoAccess);
    }
}

/// LoadLibrary of a DLL whose imports lie in a read-only section: the
/// loader binds them, then the section is read-only to the program, the
/// headers too. 32- and 64-bit.
#[cfg(feature = "std")]
#[test]
fn load_library_binds_the_imports_then_makes_their_read_only_section_so() {
    use crate::kernel::pe::testing::pe;
    let root = crate::win32::crt::TestDir::drive("image-rights").kept();
    std::fs::create_dir_all(root.join("APP")).unwrap();
    for x64 in [false, true] {
        // It imports a function of another DLL of the program's.
        let dependency = if x64 { "dep64.dll" } else { "dep32.dll" };
        std::fs::write(root.join("APP").join(dependency), pe(x64, true, &[], &["g"])).unwrap();
        let mut file = pe(x64, true, &[(dependency, &["g"])], &["f"]);
        // Its one section read-only and executable, as .text with the
        // import address table merged into it.
        let section = 0x58 + if x64 { 0xF0 } else { 0xE0 };
        file[section + 36..section + 40].copy_from_slice(&CODE.to_le_bytes());
        let image = crate::kernel::pe::PeImage::parse(file.clone()).unwrap();
        let slot = image.imports[0].first_thunk_rva;
        let name = if x64 { "APP/rx64.dll" } else { "APP/rx32.dll" };
        std::fs::write(root.join(name), &file).unwrap();
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        ctx.shared.borrow_mut().program_path = b"C:\\APP\\APP.EXE".to_vec();
        let mut memory = Memory::new(if x64 { 8 } else { 4 });
        let path = format!("C:\\{}", name.replace('/', "\\"));
        let base = crate::win32::module::load_library(&ctx, &mut memory, &path, 0).expect("loads");
        // In the file the slot holds its hint/name entry's RVA (the
        // section's raw data is at 0x200 in the file, at 0x1000 laid out).
        let at = 0x200 + (slot - 0x1000) as usize;
        let unbound = u32::from_le_bytes(file[at..at + 4].try_into().unwrap());
        let bound = if x64 { memory.read_u64(base + slot).unwrap() } else { u64::from(memory.read_u32(base + slot).unwrap()) };
        assert!(bound != 0 && bound != u64::from(unbound), "x64 {x64}: the slot bound ({bound:#x})");
        assert!(!memory.program_write(base + slot, &[0]), "x64 {x64}: the import address table is read-only");
        assert!(!memory.program_write(base, &[0]), "x64 {x64}: the headers");
        assert_eq!(said(&ctx, &mut memory, base + slot), 0x20);
    }
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(&root);
}
