//! Programs without relocations (#2652) run where they were linked, or
//! end as on Windows (`scripts/windows-oracle/notes/base2652.md`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::testing::pe;

const OPTIONAL: usize = 0x58;
const ENTRY: u32 = 0x1180;

/// A 64-bit program linked at `base` that ends with its entry point's
/// address less GetModuleHandleW(NULL), plus that handle's upper half.
fn program(base: u64) -> Vec<u8> {
    let mut file = pe(true, false, &[("KERNEL32.dll", &["ExitProcess", "GetModuleHandleW"])], &[]);
    let slots = PeImage::parse(file.clone()).unwrap().imports[0].first_thunk_rva;
    file[OPTIONAL + 16..OPTIONAL + 20].copy_from_slice(&ENTRY.to_le_bytes());
    file[OPTIONAL + 24..OPTIONAL + 32].copy_from_slice(&base.to_le_bytes());
    let mut code: Vec<u8> = Vec::new();
    // An instruction whose last four bytes are an address relative to
    // its end.
    let relative = |code: &mut Vec<u8>, bytes: &[u8], rva: u32| {
        code.extend_from_slice(bytes);
        let end = ENTRY + code.len() as u32 + 4;
        code.extend_from_slice(&rva.wrapping_sub(end).to_le_bytes());
    };
    code.extend_from_slice(&[0x48, 0x83, 0xEC, 0x28]); // sub rsp, 28h
    code.extend_from_slice(&[0x31, 0xC9]); // xor ecx, ecx
    relative(&mut code, &[0xFF, 0x15], slots + 8); // call GetModuleHandleW
    relative(&mut code, &[0x48, 0x8D, 0x0D], ENTRY); // lea rcx, [entry]
    code.extend_from_slice(&[0x48, 0x29, 0xC1]); // sub rcx, rax
    code.extend_from_slice(&[0x48, 0xC1, 0xE8, 0x20]); // shr rax, 32
    code.extend_from_slice(&[0x48, 0x01, 0xC1]); // add rcx, rax
    relative(&mut code, &[0xFF, 0x15], slots); // call ExitProcess
    let at = 0x200 + (ENTRY - 0x1000) as usize;
    assert!(file[at..at + code.len()].iter().all(|&byte| byte == 0), "room for the code");
    file[at..at + code.len()].copy_from_slice(&code);
    file
}

#[cfg(feature = "emulator")]
#[test]
fn a_program_without_relocations_runs_where_it_was_linked() {
    for base in [0x40_0000u64, 0x1000_0000, 0x1_0000_0000, 0x1_0040_0000, 0x1_4000_0000, 0x7FF6_0000_0000] {
        // Two of it at once, each in an address space of its own.
        let start = || {
            let image = PeImage::parse(program(base)).unwrap();
            let shared = Rc::new(RefCell::new(SharedState::default()));
            let vm = Vm::with_modules_shared(vec![("fixed.exe".to_owned(), image)], shared, "fixed.exe".to_owned()).unwrap();
            vm.into_process().unwrap()
        };
        for mut process in [start(), start()] {
            let result = loop {
                if let Some(result) = process.resume().unwrap() {
                    break result;
                }
            };
            assert_eq!(result.exit_code, ENTRY + (base >> 32) as u32, "{base:#x}");
        }
    }
}

/// A drive C: of the test's own, removed after it.
struct Drive(PathBuf);

impl Drop for Drive {
    fn drop(&mut self) {
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_program_that_cannot_have_its_address_starts_and_ends_with_the_status() {
    let drive = Drive(std::env::temp_dir().join(format!("otw-link-base-{}", std::process::id())));
    let _ = fs::remove_dir_all(&drive.0);
    fs::create_dir_all(&drive.0).unwrap();
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = Some(drive.0.clone()));
    let path = b"C:\\FIXED.EXE";
    // (base, CreateProcess's error, whether the process ends for it)
    for (base, refused, conflicts) in [(0x1_0000_0000u64, None, false), (0x7FFE_0000, None, true), (0x8000_0000_0000, None, true), (0x1_0000_1000, Some(193), true), (0x40_1000, Some(193), true)] {
        fs::write(drive.0.join("FIXED.EXE"), program(base)).unwrap();
        assert_eq!(crate::win32::spawn::probe(path, false, b"FIXED.EXE", b"C:\\", false).refused, refused, "{base:#x}");
        let error = Vm::from_drive(path, b"FIXED.EXE", Rc::new(RefCell::new(SharedState::default()))).err();
        assert_eq!(matches!(error, Some(StartError::Conflicting(_))), conflicts, "{base:#x}: {error:?}");
        if let Some(error) = error {
            let (title, text) = error.message("C:\\APPS\\FIXED.EXE").unwrap();
            assert_eq!(title, "FIXED.EXE - Application Error");
            assert!(text.contains(&format!("{base:#x}")) && text.contains("STATUS_CONFLICTING_ADDRESSES"), "{text}");
        }
    }
}
