//! A program that crashes (#28): CRASH.EXE (scripts/guests/crash.c, built
//! by scripts/build-crash-guest.sh) writes to address 0x10 with no
//! handler. As on Windows, the system reports it ("CRASH.EXE has stopped
//! working", with the code, the address and its module) and keeps a
//! minidump in the user's `%LOCALAPPDATA%\CrashDumps`, unless the program
//! took the crash itself (its top-level filter answered
//! EXCEPTION_EXECUTE_HANDLER) or asked for no report
//! (SEM_NOGPFAULTERRORBOX). The process ends with the exception's code
//! every time.

use std::{cell::RefCell, fs, rc::Rc};

use otw_vm::{
    vm::{NestedLauncher, Vm},
    win32::{werfault, SharedState},
};

#[path = "common/drive.rs"]
mod drive;

const CRASH_EXE: &[u8] = include_bytes!("../binaries/guests/CRASH.EXE");
const CRASH32_EXE: &[u8] = include_bytes!("../binaries/guests/CRASH32.EXE");

/// Run `C:\OTW\CRASH.EXE` with `command_line`: its exit code, and the
/// crash reported for it.
fn run(command_line: &str) -> (u32, Option<werfault::Crash>) {
    run_program("C:\\OTW\\CRASH.EXE", command_line)
}

/// Run `program` (a guest path) with `command_line`.
fn run_program(program: &str, command_line: &str) -> (u32, Option<werfault::Crash>) {
    let shared = Rc::new(RefCell::new(SharedState::default()));
    NestedLauncher::new().install(&shared);
    let vm = Vm::from_drive(program.as_bytes(), command_line.as_bytes(), shared.clone()).expect("loads");
    let code = vm.run().expect("runs to its end").exit_code;
    let pid = shared.borrow().pid;
    (code, werfault::take(pid))
}

#[test]
fn a_crash_nobody_handles_is_reported_with_a_minidump_unless_the_program_took_it() {
    let drive = drive::own("crash-vm");
    fs::create_dir_all(drive.join("OTW")).unwrap();
    fs::write(drive.join("OTW/CRASH.EXE"), CRASH_EXE).unwrap();
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");

    let (code, crash) = run("C:\\OTW\\CRASH.EXE");
    assert_eq!(code, 0xC000_0005);
    let crash = crash.expect("reported");
    assert_eq!((crash.program.as_str(), crash.code), ("CRASH.EXE", 0xC000_0005));
    let place = crash.place.clone().expect("in CRASH.EXE");
    assert!(place.starts_with("CRASH.EXE+0x"), "{place}");
    let (title, text) = werfault::dialog(&crash);
    assert_eq!(title, "CRASH.EXE");
    assert!(text.starts_with("CRASH.EXE has stopped working"), "{text}");
    // The minidump: where WER keeps them, with the exception and stack.
    let dump = crash.dump.expect("a minidump");
    assert!(dump.contains("\\CrashDumps\\CRASH.EXE."), "{dump}");
    let host = otw_vm::win32::crt::host_path(dump.as_bytes()).unwrap();
    check_dump(&fs::read(&host).unwrap(), crash.address, 9);

    // Its own filter took it: no report from the system.
    let (code, crash) = run("C:\\OTW\\CRASH.EXE filter");
    assert_eq!((code, crash), (0xC000_0005, None));
    // It asked for none.
    let (code, crash) = run("C:\\OTW\\CRASH.EXE nobox");
    assert_eq!((code, crash), (0xC000_0005, None));

    // The 32-bit program's dump: an x86 processor and context (#487).
    fs::write(drive.join("OTW/CRASH32.EXE"), CRASH32_EXE).unwrap();
    let (code, crash) = run_program("C:\\OTW\\CRASH32.EXE", "C:\\OTW\\CRASH32.EXE");
    assert_eq!(code, 0xC000_0005);
    let crash = crash.expect("reported");
    assert!(crash.place.as_deref().unwrap_or("").starts_with("CRASH32.EXE+0x"), "{crash:?}");
    let host = otw_vm::win32::crt::host_path(crash.dump.expect("a minidump").as_bytes()).unwrap();
    check_dump(&fs::read(&host).unwrap(), crash.address, 0);
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

/// What minidump readers (rust-minidump's minidump-stackwalk, WinDbg)
/// need of a crash dump, as CRASH.EXE's had when minidump-stackwalk
/// walked its stack (#487): the streams, the processor, the program's
/// module with its CodeView record, the faulting thread's context with
/// flags naming the processor, and its stack and the faulting code in
/// the memory list.
fn check_dump(bytes: &[u8], fault: u64, architecture: u16) {
    assert_eq!(&bytes[0..4], b"MDMP");
    let (count, directory) = (u32_at(bytes, 8) as usize, u32_at(bytes, 12) as usize);
    let streams: Vec<(u32, usize, usize)> = (0..count)
        .map(|i| {
            let at = directory + 12 * i;
            (u32_at(bytes, at), u32_at(bytes, at + 4) as usize, u32_at(bytes, at + 8) as usize)
        })
        .collect();
    let stream = |kind: u32| {
        let &(_, size, rva) = streams.iter().find(|s| s.0 == kind).unwrap_or_else(|| panic!("stream {kind} in {streams:?}"));
        &bytes[rva..rva + size]
    };
    for kind in [3, 4, 5, 6, 7, 15] {
        stream(kind);
    }
    let system = stream(7);
    assert_eq!(u16::from_le_bytes([system[0], system[1]]), architecture);
    // The program's module: its path and a CodeView record (RSDS).
    let modules = stream(4);
    let name = u32_at(modules, 4 + 20) as usize;
    let units: Vec<u16> = bytes[name + 4..name + 4 + u32_at(bytes, name) as usize].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    assert!(String::from_utf16_lossy(&units).starts_with("C:\\OTW\\CRASH"), "{}", String::from_utf16_lossy(&units));
    let cv = u32_at(modules, 4 + 80) as usize;
    assert!(u32_at(modules, 4 + 76) >= 24 && &bytes[cv..cv + 4] == b"RSDS");
    // The context's flags name the processor; its size is the processor's.
    let exception = stream(6);
    let (size, context) = (u32_at(exception, 160) as usize, u32_at(exception, 164) as usize);
    let (expected, flags_at, kind) = if architecture == 9 { (0x4D0, 0x30, 0x10_0000) } else { (0x2CC, 0, 0x1_0000) };
    assert_eq!(size, expected);
    assert_ne!(u32_at(bytes, context + flags_at) & kind, 0);
    // The memory list: the stack, and code round the fault.
    let memory = stream(5);
    let ranges: Vec<(u64, u64)> = (0..u32_at(memory, 0) as usize)
        .map(|i| {
            let start = u64::from_le_bytes(memory[4 + 16 * i..12 + 16 * i].try_into().unwrap());
            (start, start + u32_at(memory, 12 + 16 * i) as u64)
        })
        .collect();
    assert!(ranges.len() >= 2, "{ranges:x?}");
    assert!(ranges.iter().any(|&(start, end)| start <= fault && fault < end), "{fault:#x} in {ranges:x?}");
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
