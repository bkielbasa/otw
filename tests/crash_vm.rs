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
#[path = "common/limited.rs"]
mod limited;

use limited::Limited;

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

    // Threads waiting when it crashes: every one is in the dump with its
    // context and stack, the waiting ones where their wait returns, in
    // the program (#508).
    for (program, architecture) in [("CRASH.EXE", 9), ("CRASH32.EXE", 0)] {
        let path = format!("C:\\OTW\\{program}");
        let (code, crash) = run_program(&path, &format!("{path} threads"));
        assert_eq!(code, 0xC000_0005, "{program}");
        let crash = crash.expect("reported");
        let host = otw_vm::win32::crt::host_path(crash.dump.expect("a minidump").as_bytes()).unwrap();
        let bytes = fs::read(&host).unwrap();
        // OTW_KEEP_DUMPS=DIR: kept for a minidump reader.
        if let Some(dir) = std::env::var_os("OTW_KEEP_DUMPS") {
            fs::write(std::path::Path::new(&dir).join(format!("{program}.threads.dmp")), &bytes).unwrap();
        }
        check_dump(&bytes, crash.address, architecture);
        check_threads(&bytes, architecture, 4);
    }

    // A thread spinning in its own code on a CPU of its own
    // (OTW_PARALLEL_THREADS=1, so in an otw-vm of its own): suspended for
    // the dump, as Windows Error Reporting does, it is in it with its
    // context and stack, in the program (#642).
    // The same with the threads taking turns on one CPU (#1107): the
    // spinning thread's time slice runs out, the first thread goes on
    // and crashes, and the other is in the dump where it was stopped.
    for (program, bytes, architecture, parallel) in [("CRASH.EXE", CRASH_EXE, 9, "1"), ("CRASH32.EXE", CRASH32_EXE, 0, "1"), ("CRASH.EXE", CRASH_EXE, 9, "0"), ("CRASH32.EXE", CRASH32_EXE, 0, "0")] {
        let drive = drive.join(format!("spinner-{program}-{parallel}"));
        fs::create_dir_all(drive.join("OTW")).unwrap();
        fs::write(drive.join("OTW").join(program), bytes).unwrap();
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_otw-vm"))
            .arg("--run")
            .arg(drive.join("OTW").join(program))
            .args(["--args", "spinner"])
            .env("OTW_DRIVE_C", &drive)
            .env("OTW_HOST_CLIPBOARD", "0")
            .env("OTW_PARALLEL_THREADS", parallel)
            .env_remove("OTW_INPUT")
            .env_remove("OTW_IDLE_EXIT")
            .output_in_time();
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned() + &String::from_utf8_lossy(&output.stderr);
        assert!(stdout.contains("guest exited with status 0xc0000005"), "{program} (parallel {parallel}): {stdout}");
        let address = stdout
            .lines()
            .find_map(|line| line.split("Fault address: 0x").nth(1))
            .and_then(|rest| u64::from_str_radix(rest.split(|c: char| !c.is_ascii_hexdigit()).next()?, 16).ok())
            .unwrap_or_else(|| panic!("{program}: no fault address: {stdout}"));
        let dump = find_dump(&drive).unwrap_or_else(|| panic!("{program}: no minidump: {stdout}"));
        let bytes = fs::read(&dump).unwrap();
        check_dump(&bytes, address, architecture);
        check_threads(&bytes, architecture, 2);
        let _ = fs::remove_dir_all(&drive);
    }
}

/// The first minidump (`*.dmp`) under `dir`.
fn find_dump(dir: &std::path::Path) -> Option<std::path::PathBuf> {
    for entry in fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = find_dump(&path) {
                return Some(found);
            }
        } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("dmp")) {
            return Some(path);
        }
    }
    None
}

/// Every thread in the dump's thread list has a context of its
/// processor's size and a stack that starts at its stack pointer; each
/// one's instruction pointer is in the program (the faulting one's at the
/// fault) or, waiting in WaitForSingleObject, in NTDLL's system call stub
/// of the wait, as on Windows (#1570; its stack pointer at the return
/// address into the program).
fn check_threads(bytes: &[u8], architecture: u16, count: usize) {
    let (streams, directory) = (u32_at(bytes, 8) as usize, u32_at(bytes, 12) as usize);
    let stream = |kind: u32| {
        let at = (0..streams).map(|i| directory + 12 * i).find(|&at| u32_at(bytes, at) == kind).expect("the stream");
        &bytes[u32_at(bytes, at + 8) as usize..][..u32_at(bytes, at + 4) as usize]
    };
    let modules = stream(4);
    let base = u64::from_le_bytes(modules[4..12].try_into().unwrap());
    let size = u32_at(modules, 12) as u64;
    let threads = stream(3);
    assert_eq!(u32_at(threads, 0) as usize, count, "threads in the list");
    let (context_size, sp_at, ip_at, wide) = if architecture == 9 { (0x4D0, 0x98, 0xF8, true) } else { (0x2CC, 0xC4, 0xB8, false) };
    let value = |at: usize| if wide { u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap()) } else { u32_at(bytes, at) as u64 };
    let mut ids = Vec::new();
    for i in 0..count {
        let entry = &threads[4 + 48 * i..4 + 48 * (i + 1)];
        ids.push(u32_at(entry, 0));
        assert_eq!(u32_at(entry, 40) as usize, context_size, "thread {i}'s context");
        let context = u32_at(entry, 44) as usize;
        let (stack_start, stack_size) = (u64::from_le_bytes(entry[24..32].try_into().unwrap()), u32_at(entry, 32));
        assert!(stack_size >= 0x20, "thread {i}'s stack: {stack_size:#x}");
        assert_eq!(stack_start, value(context + sp_at), "thread {i}'s stack starts at its stack pointer");
        let ip = value(context + ip_at);
        let in_program = |at: u64| at >= base && at < base + size;
        let ntdll = u64::from(otw_vm::kernel::memory::NTDLL_HANDLE)..u64::from(otw_vm::kernel::memory::NTDLL_HANDLE) + u64::from(otw_vm::kernel::memory::NTDLL_SIZE);
        let back = || {
            let sp = (value(context + sp_at) - stack_start) as usize;
            let stack = u32_at(entry, 36) as usize + sp;
            if wide { u64::from_le_bytes(bytes[stack..stack + 8].try_into().unwrap()) } else { u32_at(bytes, stack) as u64 }
        };
        assert!(in_program(ip) || (ntdll.contains(&ip) && in_program(back())), "thread {i} at {ip:#x}, not in the program ({base:#x}+{size:#x}) nor waiting in NTDLL");
    }
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), count, "{ids:?}");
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
