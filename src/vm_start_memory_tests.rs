//! Programs started with too little memory (#2853): the start fails, says
//! so and gives back what it took. (The kernel stopped: the fourth of an
//! Electron program's processes asked for a block it could not have.)

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::testing::{big, pe, with_clr_header};
use crate::platform::sized::TestHeap;
use crate::win32::crt::TestDir;

/// A block whose size comes from a program's file is at least this large
/// here. (The lists of the subsystem's own functions are smaller; one of
/// them that cannot be had ends the process alone, `contain::verdict`.)
const LARGE: usize = 0x40_0000;

fn start(path: &str) -> Result<Vm, StartError> {
    Vm::from_drive(path.as_bytes(), path.as_bytes(), Rc::new(RefCell::new(SharedState::default())))
}

/// The programs started here: with a DLL of its own beside it and MSVCRT's
/// variables, 64-bit and 32-bit, and a .NET one that runs as a 64-bit one.
fn programs(drive: &TestDir) -> Vec<String> {
    for is64 in [true, false] {
        let folder = drive.join(is64.to_string());
        fs::create_dir_all(&folder).unwrap();
        let imports: &[(&str, &[&str])] = &[("KERNEL32.dll", &["ExitProcess"]), ("MSVCRT.dll", &["_acmdln"]), ("BESIDE.dll", &["need"])];
        fs::write(folder.join("APP.EXE"), big(pe(is64, false, imports, &[]), LARGE + 0x8_0000)).unwrap();
        fs::write(folder.join("BESIDE.dll"), big(pe(is64, true, &[], &["need"]), LARGE + 0x6_0000)).unwrap();
    }
    let assembly = big(with_clr_header(pe(false, false, &[], &[]), 1), LARGE + 0x8_0000);
    fs::write(drive.join("NET.EXE"), assembly).unwrap();
    ["C:\\true\\APP.EXE", "C:\\false\\APP.EXE", "C:\\NET.EXE"].map(String::from).to_vec()
}

#[test]
fn a_start_that_runs_out_of_memory_anywhere_fails_and_gives_all_back() {
    let drive = TestDir::drive("start-memory");
    for path in programs(&drive) {
        // (What is made once for all programs is made.)
        drop(start(&path).unwrap());
        let mut refusals = 0;
        for given in 0.. {
            let ((said, refused), kept) = TestHeap::net(|| {
                let (started, refused) = TestHeap::refusing(LARGE, given, || start(&path));
                (started.err().map(|error| matches!(error, StartError::NoMemory(_))), refused)
            });
            if !refused {
                assert_eq!(said, None, "{path}: starts with memory for all of it");
                break;
            }
            refusals += 1;
            assert_eq!(said, Some(true), "{path}: without its large block {given}");
            assert!(kept < LARGE as i64 / 2, "{path}: {kept} bytes kept after block {given}");
        }
        // Its file and its image, at least.
        assert!(refusals >= 2, "{path}: {refusals}");
    }
}

/// How many times a process holds its program and DLL: while it is loaded,
/// once (the images laid out; a .NET program's file too, read whole), and
/// not at all once the kernel has made its pages of them. (They were held
/// three times over: the files' bytes, and the images in lists grown to
/// twice their size, for as long as the process ran.)
#[test]
fn a_started_programs_images_are_held_once_and_let_go() {
    let drive = TestDir::drive("start-copies");
    // What any program's state takes: a small one's of each kind, without
    // its image.
    let native = |is64: bool| pe(is64, false, &[("KERNEL32.dll", &["ExitProcess"])], &[]);
    let small = [native(true), native(false), with_clr_header(pe(false, false, &[], &[]), 1)].map(|file| {
        fs::write(drive.join("SMALL.EXE"), file).unwrap();
        drop(start("C:\\SMALL.EXE").unwrap());
        let (vm, held) = TestHeap::net(|| start("C:\\SMALL.EXE").unwrap());
        // (Up to its command line, 1 MiB above its base.)
        held - vm.modules()[0].memory.len() as i64
    });
    for (path, small) in programs(&drive).into_iter().zip(small) {
        drop(start(&path).unwrap());
        let (mut vm, held) = TestHeap::net(|| start(&path).unwrap());
        let held = held - small;
        let images: i64 = vm.modules().iter().map(|module| i64::from(module.image.size_of_image)).sum();
        let copies = if vm.image().parts.is_some() { 1 } else { 2 };
        let rest = images / 8;
        assert!((images * copies - rest..images * copies + rest).contains(&held), "{path}: {held} bytes for images of {images}");
        let ((), let_go) = TestHeap::net(|| vm.let_go_images());
        assert!(held + let_go < rest, "{path}: {} bytes left", held + let_go);
        assert!(vm.modules().iter().all(|module| module.image.size_of_image != 0), "its numbers stay");
    }
}

#[test]
fn create_process_fails_for_a_program_there_is_no_memory_for() {
    let drive = TestDir::drive("start-memory-probe");
    for path in programs(&drive) {
        let probe = || win32::spawn::probe(path.as_bytes(), false, b"", b"C:\\", false).refused;
        assert_eq!(probe(), None);
        for given in 0.. {
            let (error, refused) = TestHeap::refusing(LARGE, given, probe);
            if !refused {
                // (Its file, where it is read whole.)
                assert!(given >= 1, "{path}: room for its image is asked for");
                break;
            }
            assert_eq!(error, Some(win32::spawn::NO_MEMORY), "{path}: block {given}");
        }
    }
}

#[test]
fn who_waits_for_such_a_program_is_told_and_the_user_too() {
    let (title, text) = StartError::NoMemory("the command line".into()).message("C:\\APPS\\APP.EXE").unwrap();
    assert_eq!(title, "APP.EXE - Application Error");
    assert!(text.contains("not enough memory to start APP.EXE"), "{text}");
    assert_eq!(StartError::from(VmError::NoMemory("x".into())), StartError::NoMemory("x".into()));
}
