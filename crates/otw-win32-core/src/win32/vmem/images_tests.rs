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
    note_loaded(&ctx, &mut memory, BASE);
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
    let expected = [(0x0000, 0x02), (0x1000, 0x20), (0x2FFF, 0x20), (0x3000, 0x02), (0x4000, 0x02), (0x5000, 0x08), (0x6000, 0x80), (0x7000, 0x02)];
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
    assert_eq!(page_protection(&packed, 0), 0x80, "code and data share the first page: written and run");
    assert_eq!(page_protection(&packed, 0x1000), 0x08);
    assert_eq!(page_protection(&[Section { start: 0x200, end: 0x400, flags: RDATA }], 0), 0x02);
}

/// After the loader: the headers, code and read-only data fault on the
/// program's write, its data does not; VirtualQuery says what the rights
/// are (the data written: PAGE_READWRITE); OTW still writes there (an
/// import bound late). PE32 and PE32+.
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
        // (Not written: copy-on-write, #1448.)
        assert_eq!(crate::win32::vmem::virtual_protect(&ctx, &mut memory, BASE + 0x3000, 0x1000, 0x02), Ok(0x08));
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

/// A 64-bit program linked at 0x1_4000_0000 without relocations (MinGW's
/// vlc-cache-gen.exe): mapped there, where it runs, and at that base cut
/// to 32 bits, where the subsystem knows it (#129): the same pages.
const LOW: u32 = 0x4000_0000;
const HIGH: u64 = 0x1_4000_0000;
const MEM_IMAGE: u32 = 0x100_0000;

/// Such a program laid out at LOW (headers, code at 0x1000, read-only data
/// at 0x2000, data at 0x3000..0x5000) and loaded: rights given.
fn high_program() -> (ApiContext, Memory) {
    let mut ctx = ApiContext::default();
    ctx.image_base = LOW;
    ctx.shared.borrow_mut().x64 = true;
    let mut memory = Memory::new(8);
    let sections = [(0x1000, 0x1000, CODE), (0x2000, 0x1000, RDATA), (0x3000, 0x2000, DATA)];
    let pe = LOW + 0x80;
    memory.write_bytes(LOW, b"MZ").unwrap();
    memory.write_u32(LOW + 0x3C, 0x80).unwrap();
    memory.write_bytes(pe, b"PE\0\0").unwrap();
    memory.write_bytes(pe + 6, &(sections.len() as u16).to_le_bytes()).unwrap();
    // SizeOfOptionalHeader; Characteristics 0x2F (a program, relocations
    // stripped); PE32+, its ImageBase the high one.
    memory.write_bytes(pe + 20, &[0xF0, 0, 0x2F, 0]).unwrap();
    memory.write_bytes(pe + 24, &0x20Bu16.to_le_bytes()).unwrap();
    memory.write_bytes(pe + 24 + 24, &HIGH.to_le_bytes()).unwrap();
    memory.write_bytes(pe + 4, &0x8664u16.to_le_bytes()).unwrap();
    memory.write_u32(pe + 24 + 56, 0x5000).unwrap();
    for (index, &(rva, virtual_size, flags)) in sections.iter().enumerate() {
        let header = pe + 24 + 0xF0 + index as u32 * 40;
        memory.write_u32(header + 8, virtual_size).unwrap();
        memory.write_u32(header + 12, rva).unwrap();
        memory.write_u32(header + 36, flags).unwrap();
    }
    ctx.modules.borrow_mut().push(crate::win32::LoadedModule { name: "VLC-CACHE-GEN.EXE".into(), image_base: LOW, size: 0x5000, ..Default::default() });
    note_loaded(&ctx, &mut memory, LOW);
    give_rights(&ctx, &mut memory, LOW);
    (ctx, memory)
}

/// VirtualQuery (the 64-bit entry point) at `at`: base, allocation base,
/// size, protection, type.
fn query64(ctx: &ApiContext, memory: &mut Memory, at: u64) -> (u64, u64, u64, u32, u32) {
    const INFO: u32 = 0x2000_0000;
    let returned = crate::win32::nt::call(ctx, memory, "VirtualQuery", &[at, u64::from(INFO), 48]).unwrap().value;
    assert_eq!(returned, 48, "VirtualQuery at {at:#x}");
    let bytes = memory.read_bytes(INFO, 48).unwrap();
    let wide = |at: usize| u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap());
    let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    (wide(0), wide(8), wide(24), word(36), word(40))
}

/// The program's writes at its own (high) addresses fault where Windows'
/// would: the headers, its code and read-only data, the access violation
/// at the address written; at the low view too. Its data is written there
/// and seen at the low view, and VirtualQuery at the high address says the
/// image is there, the data page PAGE_WRITECOPY until written, then
/// PAGE_READWRITE, a region of its own. DEP knows the high view's code
/// from its data.
#[test]
fn a_program_mapped_above_4_gib_has_its_sections_rights_at_its_own_addresses() {
    let (ctx, mut memory) = high_program();
    assert_eq!(high_base(&mut memory, LOW), Some(HIGH));
    for (rva, writes) in [(0x10u32, false), (0x1004, false), (0x2FF0, false), (0x3008, true), (0x4FF8, true)] {
        let high = HIGH + u64::from(rva);
        let expected = if writes { Ok(()) } else { Err(high) };
        assert_eq!(memory.program_write64(high, &[0x5A]), expected, "the program's write at the high {rva:#x}");
        assert_eq!(memory.program_write(LOW + rva, &[0x5A]), writes, "the program's write at the low {rva:#x}");
    }
    // A write straddling the end of the read-only data into the data
    // faults at the first byte it may not write.
    assert_eq!(memory.program_write64(HIGH + 0x2FFE, &[1, 2, 3, 4]), Err(HIGH + 0x2FFE));
    assert_eq!(memory.read_u32(LOW + 0x3008).unwrap() & 0xFF, 0x5A, "the same pages");
    // VirtualQuery at the high addresses: the image there, as on Windows.
    assert_eq!(query64(&ctx, &mut memory, HIGH + 0x10), (HIGH, HIGH, 0x1000, 0x02, MEM_IMAGE));
    assert_eq!(query64(&ctx, &mut memory, HIGH + 0x1800), (HIGH + 0x1000, HIGH, 0x1000, 0x20, MEM_IMAGE));
    assert_eq!(query64(&ctx, &mut memory, HIGH + 0x3008), (HIGH + 0x3000, HIGH, 0x2000, 0x04, MEM_IMAGE), "both written");
    assert_eq!(query64(&ctx, &mut memory, HIGH + 0x4000), (HIGH + 0x4000, HIGH, 0x1000, 0x04, MEM_IMAGE), "written");
    // VirtualQueryEx of the process itself the same.
    const INFO: u32 = 0x2000_0100;
    assert_eq!(crate::win32::nt::call(&ctx, &mut memory, "VirtualQueryEx", &[u64::MAX, HIGH + 0x1800, u64::from(INFO), 48]).unwrap().value, 48);
    assert_eq!(memory.read_u64(INFO).unwrap(), HIGH + 0x1000);
    // Code may run in the high view's code, not its data.
    assert_eq!(crate::win32::vmem::executable(&ctx, &mut memory, HIGH + 0x1004), Some(true));
    assert_eq!(crate::win32::vmem::executable(&ctx, &mut memory, HIGH + 0x3008), Some(false));
    // Past the image, or an image with no high view: nothing of the image.
    assert_eq!(image_at(&ctx, &mut memory, HIGH + 0x5000), None);
    assert_eq!(crate::win32::vmem::image_query_high(&ctx, &mut memory, HIGH + 0x5000), None);
}

/// A data page not written yet is PAGE_WRITECOPY at the high address, and
/// once written there PAGE_READWRITE (#1448: the pages are the same).
#[test]
fn a_write_at_the_high_view_turns_its_data_page_from_write_copy_to_read_write() {
    let (ctx, mut memory) = high_program();
    assert_eq!(query64(&ctx, &mut memory, HIGH + 0x3000), (HIGH + 0x3000, HIGH, 0x2000, 0x08, MEM_IMAGE));
    memory.program_write64(HIGH + 0x4010, &[7]).unwrap();
    assert_eq!(query64(&ctx, &mut memory, HIGH + 0x3000), (HIGH + 0x3000, HIGH, 0x1000, 0x08, MEM_IMAGE));
    assert_eq!(query64(&ctx, &mut memory, HIGH + 0x4000), (HIGH + 0x4000, HIGH, 0x1000, 0x04, MEM_IMAGE));
}

/// VirtualProtect at the high address (the 64-bit entry point) answers
/// the old protection and changes what the program's write does at both
/// of the image's addresses; one at the low address changes the high one
/// too; VirtualQuery at the high address agrees.
#[test]
fn virtual_protect_at_the_high_view_changes_the_rights_at_both_addresses() {
    let (ctx, mut memory) = high_program();
    const OLD: u32 = 0x2000_0200;
    let at = HIGH + 0x1010;
    assert!(memory.program_write64(at, &[0xCC]).is_err());
    assert_eq!(crate::win32::nt::call(&ctx, &mut memory, "VirtualProtect", &[at, 5, 0x40, u64::from(OLD)]).unwrap().value, 1);
    assert_eq!(memory.read_u32(OLD), Some(0x20));
    assert_eq!(memory.program_write64(at, &[0xE9, 1, 2, 3, 4]), Ok(()));
    assert!(memory.program_write(LOW + 0x1010, &[0xE9]));
    assert_eq!(query64(&ctx, &mut memory, at).3, 0x40);
    assert!(memory.program_write64(HIGH + 0x2000, &[1]).is_err(), "the next page keeps its rights");
    // Back to read-execute at the low address: both fault again.
    assert_eq!(crate::win32::vmem::virtual_protect(&ctx, &mut memory, LOW + 0x1010, 1, 0x20), Ok(0x40));
    assert_eq!(memory.program_write64(at, &[0x90]), Err(at));
    assert!(!memory.program_write(LOW + 0x1010, &[0x90]));
    assert_eq!(query64(&ctx, &mut memory, at).3, 0x20);
    // The headers made writable and back.
    assert_eq!(crate::win32::nt::call(&ctx, &mut memory, "VirtualProtect", &[HIGH, 1, 0x04, u64::from(OLD)]).unwrap().value, 1);
    assert_eq!(memory.read_u32(OLD), Some(0x02));
    assert_eq!(memory.program_write64(HIGH + 0x40, &[1]), Ok(()));
    assert_eq!(crate::win32::nt::call(&ctx, &mut memory, "VirtualProtect", &[HIGH, 1, 0x02, u64::from(OLD)]).unwrap().value, 1);
    assert_eq!(memory.read_u32(OLD), Some(0x04), "written: PAGE_READWRITE");
    assert_eq!(memory.program_write64(HIGH + 0x40, &[1]), Err(HIGH + 0x40));
}

/// What `scripts/windows-oracle/img1448.c` measured on Windows (#1448) of
/// the DLL `img1448d.c`: loaded at its base (`fixed`), away from it with
/// its base taken, so NTDLL relocated it (`moved`), and built
/// dynamic-base (`aslr`).
const IMG1448_X64: &str = include_str!("../testdata/img1448-windows-x64.txt");
const IMG1448_X86: &str = include_str!("../testdata/img1448-windows-x86.txt");

fn hex(text: &str) -> u32 {
    let text = text.trim_start_matches('+').trim_end_matches(':');
    u32::from_str_radix(text.trim_start_matches("0x"), 16).unwrap_or_else(|_| panic!("hex {text}"))
}

/// Lay out at BASE an image as the measured DLL is: its sections (from
/// the `sec` lines), its import address table, its base relocations (the
/// pointers at the start of `.ptrs`, and in a 32-bit DLL the import call
/// in its code: those NTDLL wrote where it moved the DLL), linked for
/// `linked` and dynamic-base or not.
fn lay_out_measured(memory: &mut Memory, x64: bool, lines: &[&str], linked: u64, dynamic: bool) -> u32 {
    let mut sections = Vec::new();
    let mut iat = (0, 0);
    let mut ptrs = 0;
    for line in lines {
        let words: Vec<&str> = line.split_whitespace().collect();
        match words[1] {
            "sec" => sections.push((words[2].to_string(), hex(words[4]), hex(words[6]), hex(words[8]))),
            "iat" => iat = (hex(words[2]), hex(words[4])),
            "sym" if words[2] == "ptrs" => ptrs = hex(words[3]),
            _ => {}
        }
    }
    let reloc = sections.iter().find(|s| s.0 == ".reloc").expect(".reloc").1;
    let size = sections.iter().map(|s| (s.1 + s.2).next_multiple_of(0x1000)).max().unwrap();
    let pe = BASE + 0x80;
    let optional = pe + 24;
    memory.write_bytes(BASE, b"MZ").unwrap();
    memory.write_u32(BASE + 0x3C, 0x80).unwrap();
    memory.write_bytes(pe, b"PE\0\0").unwrap();
    memory.write_bytes(pe + 6, &(sections.len() as u16).to_le_bytes()).unwrap();
    let optional_size = if x64 { 0xF0u16 } else { 0xE0 };
    memory.write_bytes(pe + 20, &optional_size.to_le_bytes()).unwrap();
    memory.write_bytes(optional, &(if x64 { 0x20Bu16 } else { 0x10B }).to_le_bytes()).unwrap();
    if x64 {
        memory.write_bytes(optional + 24, &linked.to_le_bytes()).unwrap();
    } else {
        memory.write_u32(optional + 28, linked as u32).unwrap();
    }
    memory.write_bytes(optional + 70, &(if dynamic { 0x40u16 } else { 0 }).to_le_bytes()).unwrap();
    let directories = optional + if x64 { 112 } else { 96 };
    memory.write_u32(directories - 4, 16).unwrap();
    // The relocations: a block per page, entries 4-aligned.
    let (kind, width) = if x64 { (10u16, 8) } else { (3, 4) };
    let mut blocks: Vec<(u32, Vec<u16>)> = Vec::new();
    if !x64 {
        blocks.push((0x1000, vec![3 << 12 | 2]));
    }
    blocks.push((ptrs, (0..3).map(|i| kind << 12 | (i * width)).collect()));
    let mut table = Vec::new();
    for (page, mut entries) in blocks {
        if entries.len() % 2 == 1 {
            entries.push(0);
        }
        table.extend_from_slice(&page.to_le_bytes());
        table.extend_from_slice(&(8 + 2 * entries.len() as u32).to_le_bytes());
        entries.iter().for_each(|e| table.extend_from_slice(&e.to_le_bytes()));
    }
    memory.write_bytes(BASE + reloc, &table).unwrap();
    memory.write_u32(directories + 5 * 8, reloc).unwrap();
    memory.write_u32(directories + 5 * 8 + 4, table.len() as u32).unwrap();
    memory.write_u32(directories + 12 * 8, iat.0).unwrap();
    memory.write_u32(directories + 12 * 8 + 4, iat.1).unwrap();
    let table = optional + u32::from(optional_size);
    for (index, (_, rva, virtual_size, flags)) in sections.iter().enumerate() {
        let header = table + index as u32 * 40;
        memory.write_bytes(header, b".sect\0\0\0").unwrap();
        memory.write_u32(header + 8, *virtual_size).unwrap();
        memory.write_u32(header + 12, *rva).unwrap();
        memory.write_u32(header + 16, virtual_size.next_multiple_of(0x200)).unwrap();
        memory.write_u32(header + 36, *flags).unwrap();
    }
    size
}

/// One measured module's lines replayed: laid out and loaded, then each
/// write, VirtualProtect, VirtualQuery and walk of its regions in turn.
fn replay_img1448(x64: bool, text: &str, name: &str) {
    let lines: Vec<&str> = text.lines().filter(|l| l.split_whitespace().next() == Some(name)).collect();
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = x64;
    let mut memory = Memory::new(if x64 { 8 } else { 4 });
    let (linked, dynamic) = match name {
        "fixed" => (u64::from(BASE), false),
        "moved" => (0x6000_0000, false),
        _ => (0x6000_0000, true),
    };
    let size = lay_out_measured(&mut memory, x64, &lines, linked, dynamic);
    ctx.modules.borrow_mut().push(crate::win32::LoadedModule { name: "IMG1448D.dll".into(), image_base: BASE, size, ..Default::default() });
    note_loaded(&ctx, &mut memory, BASE);
    give_rights(&ctx, &mut memory, BASE);
    let region = |values: [u32; 7]| {
        format!("+{:#x} ap {:#x} size {:#x} state {:#x} prot {:#x} type {:#x}", values[0] - BASE, values[2], values[3], values[4], values[5], values[6])
    };
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        let words: Vec<&str> = line.split_whitespace().collect();
        let context = format!("x64 {x64}: {line}");
        match words[1] {
            "w" => assert!(memory.program_write(BASE + hex(words[3]), &[0x5A]), "{context}"),
            "vp" => {
                let at = BASE + hex(words[3]);
                let size = if words[2].starts_with("data12-") { 0x2000 } else { 1 };
                let old = crate::win32::vmem::virtual_protect(&ctx, &mut memory, at, size, hex(words[5]));
                assert_eq!(words[6], "ok", "{context}");
                assert_eq!(old, Ok(hex(words[8])), "{context}");
            }
            "q" => {
                let values = crate::win32::vmem::image_query(&ctx, &mut memory, BASE + (hex(words[3]) & !0xFFF)).expect("an image page");
                let (_, said) = line.split_once(": ").unwrap();
                assert_eq!(region(values), said.replace(" a=img", ""), "{context}");
            }
            "walk" => {
                // The walk's lines, in a row: the image region by region.
                let step = words[2];
                let mut expected = Vec::new();
                while index < lines.len() && lines[index].split_whitespace().nth(2) == Some(step) && lines[index].contains(" walk ") {
                    expected.push(lines[index].split_once(": ").unwrap().1.to_string());
                    index += 1;
                }
                let mut walked = Vec::new();
                let mut at = BASE;
                while at < BASE + size {
                    let values = crate::win32::vmem::image_query(&ctx, &mut memory, at).expect("an image page");
                    walked.push(region(values));
                    at += values[3];
                }
                assert_eq!(walked, expected, "x64 {x64}: {name} walk {step}");
                continue;
            }
            _ => {}
        }
        index += 1;
    }
}

/// A loaded DLL's writable pages are PAGE_WRITECOPY (code and data
/// PAGE_EXECUTE_WRITECOPY) until written, then PAGE_READWRITE
/// (PAGE_EXECUTE_READWRITE), each written page a region of its own;
/// VirtualProtect keeps PAGE_READWRITE asked as PAGE_WRITECOPY on a page
/// not written and answers the old protection VirtualQuery said; the
/// import address table's page and the pages NTDLL relocated count as
/// written, a dynamic-base DLL's relocations do not. As measured on
/// Windows, 64- and 32-bit.
#[test]
fn image_pages_are_write_copy_until_written_as_measured_on_windows() {
    for (x64, text) in [(true, IMG1448_X64), (false, IMG1448_X86)] {
        for name in ["fixed", "moved", "aslr"] {
            replay_img1448(x64, text, name);
        }
    }
}
