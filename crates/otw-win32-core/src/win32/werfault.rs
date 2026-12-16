//! A program's crash, reported as Windows Error Reporting does (#28):
//! when an exception nobody handled ends a process, "<program> has
//! stopped working" with the exception's code, its address and the module
//! it was in, and a minidump of the process in the user's
//! `%LOCALAPPDATA%\CrashDumps` (WER's LocalDumps place), which debuggers
//! and `dbghelp` crash reporters read.
//!
//! As on Windows, there is no report when the program asked for none
//! (SetErrorMode's SEM_NOGPFAULTERRORBOX) or its own top-level filter
//! (SetUnhandledExceptionFilter) took the crash (answered
//! EXCEPTION_EXECUTE_HANDLER): crash reporters do their own. The
//! dispatchers that find nobody handled an exception call [`report`];
//! whoever runs the process asks [`take`] once it has ended, and shows
//! [`dialog`].

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::platform::sync::Mutex;
use crate::win32::{ApiContext, GuestMemory};

/// What a crash report says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Crash {
    /// The program's file name (`CRASH.EXE`).
    pub program: String,
    pub code: u32,
    pub address: u64,
    /// `module+offset` of the address, when it is in a module.
    pub place: Option<String>,
    /// The minidump's path (guest), when one was written.
    pub dump: Option<String>,
}

/// The crashes of processes not yet ended, by process id.
static CRASHES: Mutex<Vec<(u32, Crash)>> = Mutex::new(Vec::new());

/// Whether reports are on: `OTW_CRASH_REPORTS=0` turns them off (test
/// runs of programs that crash on purpose).
fn enabled() -> bool {
    std::env::var("OTW_CRASH_REPORTS").map_or(true, |v| v != "0")
}

/// Whether to write minidumps: `OTW_CRASH_DUMPS=0` turns them off.
fn dumps_enabled() -> bool {
    std::env::var("OTW_CRASH_DUMPS").map_or(true, |v| v != "0")
}

/// An exception nobody handled is ending the process: its record and
/// context are at `record` and `context` (the process's own layout).
/// Notes the crash (once per process) and writes the minidump.
pub fn report(ctx: &ApiContext, memory: &mut dyn GuestMemory, record: u64, context: u64) {
    if !enabled() || !super::xp::reports_crash(ctx) {
        return;
    }
    let pid = ctx.shared.borrow().pid;
    if CRASHES.lock().unwrap().iter().any(|(p, _)| *p == pid) {
        return;
    }
    let wide = memory.ptr_size() == 8;
    let (Ok(record), Ok(context)) = (u32::try_from(record), u32::try_from(context)) else { return };
    let code = memory.read_u32(record).unwrap_or(0);
    let address = if wide { memory.read_u64(record + 0x10).unwrap_or(0) } else { memory.read_u32(record + 0x0C).unwrap_or(0) as u64 };
    let place = module_place(&ctx.modules.borrow(), address);
    let program = program_name(&ctx.shared.borrow().program_path);
    let dump = dumps_enabled().then(|| write_dump(ctx, memory, &program, pid, record, context)).flatten();
    let crash = Crash { program, code, address, place, dump };
    let (_, text) = dialog(&crash);
    eprintln!("[werfault] {}", text.replace("\n\n", "\n").replace('\n', "; "));
    CRASHES.lock().unwrap().push((pid, crash));
}

/// The crash of process `pid`, once it has ended (and forgotten then).
pub fn take(pid: u32) -> Option<Crash> {
    let mut crashes = CRASHES.lock().unwrap();
    let index = crashes.iter().position(|(p, _)| *p == pid)?;
    Some(crashes.remove(index).1)
}

/// The dialog's title and text, as Windows words it.
pub fn dialog(crash: &Crash) -> (String, String) {
    let mut text = format!(
        "{} has stopped working\n\nA problem caused the program to stop working correctly. Windows closed the program.\n\nException code: {:#010x}{}\nFault address: {:#x}",
        crash.program,
        crash.code,
        exception_name(crash.code).map(|name| format!(" ({name})")).unwrap_or_default(),
        crash.address
    );
    if let Some(place) = &crash.place {
        text.push_str(&format!(" ({place})"));
    }
    if let Some(dump) = &crash.dump {
        text.push_str(&format!("\n\nA crash dump was saved as {dump}"));
    }
    (crash.program.clone(), text)
}

/// The usual exception codes' names.
fn exception_name(code: u32) -> Option<&'static str> {
    Some(match code {
        0xC000_0005 => "access violation",
        0xC000_001D => "illegal instruction",
        0xC000_0094 => "integer division by zero",
        0xC000_0095 => "integer overflow",
        0xC000_00FD => "stack overflow",
        0xC000_0096 => "privileged instruction",
        0xC000_0025 => "noncontinuable exception",
        0xC000_0409 => "stack buffer overrun",
        0xC000_0374 => "heap corruption",
        0x8000_0003 => "breakpoint",
        0xE06D_7363 => "C++ exception",
        0xE043_4352 => ".NET exception",
        _ => return None,
    })
}

/// `module+offset` of `address`, if a loaded module holds it.
fn module_place(modules: &[super::LoadedModule], address: u64) -> Option<String> {
    let address = u32::try_from(address).ok()?;
    modules
        .iter()
        .find(|m| address >= m.image_base && address - m.image_base < m.size)
        .map(|m| format!("{}+{:#x}", m.name, address - m.image_base))
}

/// The file name of a program's guest path.
fn program_name(path: &[u8]) -> String {
    let path = String::from_utf8_lossy(path);
    let name = path.rsplit(['\\', '/']).next().unwrap_or("");
    if name.is_empty() { String::from("The program") } else { String::from(name) }
}

/// Where a dump of `program` (process `pid`) goes: WER's LocalDumps
/// name, `<program>.<pid>.dmp`, in `local_app_data\CrashDumps`.
pub fn dump_path(local_app_data: &str, program: &str, pid: u32) -> String {
    format!("{}\\CrashDumps\\{program}.{pid}.dmp", local_app_data.trim_end_matches('\\'))
}

/// Write the minidump; its guest path.
fn write_dump(ctx: &ApiContext, memory: &mut dyn GuestMemory, program: &str, pid: u32, record: u32, context: u32) -> Option<String> {
    let local = super::env::get(ctx, "LOCALAPPDATA").unwrap_or_else(|| String::from("C:\\WINDOWS\\Local Settings\\Application Data"));
    let guest = dump_path(&local, program, pid);
    let host = super::crt::host_path(guest.as_bytes())?;
    let bytes = super::nt6::crash_dump(ctx, memory, record, context);
    if let Some(folder) = host.parent() {
        std::fs::create_dir_all(folder).ok()?;
    }
    std::fs::write(&host, bytes).ok()?;
    Some(guest)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn crash() -> Crash {
        Crash {
            program: String::from("CRASH.EXE"),
            code: 0xC000_0005,
            address: 0x40_1234,
            place: Some(String::from("CRASH.EXE+0x1234")),
            dump: Some(String::from("C:\\Users\\Alice\\AppData\\Local\\CrashDumps\\CRASH.EXE.4100.dmp")),
        }
    }

    #[test]
    fn the_dialog_says_the_program_stopped_with_code_address_module_and_dump() {
        let (title, text) = dialog(&crash());
        assert_eq!(title, "CRASH.EXE");
        assert!(text.starts_with("CRASH.EXE has stopped working\n\n"), "{text}");
        assert!(text.contains("Exception code: 0xc0000005 (access violation)\n"), "{text}");
        assert!(text.contains("Fault address: 0x401234 (CRASH.EXE+0x1234)"), "{text}");
        assert!(text.ends_with("A crash dump was saved as C:\\Users\\Alice\\AppData\\Local\\CrashDumps\\CRASH.EXE.4100.dmp"), "{text}");
        let bare = Crash { place: None, dump: None, code: 0xE000_0001, ..crash() };
        let (_, text) = dialog(&bare);
        assert!(text.contains("Exception code: 0xe0000001\nFault address: 0x401234"), "{text}");
        assert!(!text.contains("dump"), "{text}");
    }

    #[test]
    fn dumps_go_to_the_user_s_crash_dumps_folder() {
        assert_eq!(dump_path("C:\\Users\\Alice\\AppData\\Local", "CRASH.EXE", 4100), "C:\\Users\\Alice\\AppData\\Local\\CrashDumps\\CRASH.EXE.4100.dmp");
        assert_eq!(dump_path("C:\\X\\", "A.EXE", 1), "C:\\X\\CrashDumps\\A.EXE.1.dmp");
        assert_eq!(program_name(b"C:\\OTW\\CRASH.EXE"), "CRASH.EXE");
        assert_eq!(program_name(b""), "The program");
    }

    #[test]
    fn a_crash_is_reported_once_per_process_with_its_place_and_dump() {
        let (ctx, mut memory) = crate::win32::nt6::testing::x64();
        let _drive = crate::win32::crt::TestDir::drive("werfault");
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.pid = 0x7A01;
            shared.program_path = b"C:\\OTW\\CRASH.EXE".to_vec();
        }
        ctx.modules.borrow_mut().push(crate::win32::LoadedModule { name: String::from("CRASH.EXE"), image_base: 0x40_0000, size: 0x1_0000, ..Default::default() });
        let _ = memory.write_u32(0x2000, 0xC000_0005);
        let _ = memory.write_bytes(0x2010, &0x40_1234u64.to_le_bytes());
        report(&ctx, &mut memory, 0x2000, 0x3000);
        // A second report (the filter's after the dispatcher's): the first stays.
        let _ = memory.write_u32(0x2000, 0x8000_0003);
        report(&ctx, &mut memory, 0x2000, 0x3000);
        let crash = take(0x7A01).unwrap();
        assert_eq!((crash.program.as_str(), crash.code, crash.address), ("CRASH.EXE", 0xC000_0005, 0x40_1234));
        assert_eq!(crash.place.as_deref(), Some("CRASH.EXE+0x1234"));
        let dump = crash.dump.unwrap();
        assert!(dump.ends_with("\\CrashDumps\\CRASH.EXE.31233.dmp"), "{dump}");
        let host = crate::win32::crt::host_path(dump.as_bytes()).unwrap();
        assert_eq!(&std::fs::read(host).unwrap()[0..4], b"MDMP");
        assert_eq!(take(0x7A01), None, "taken once");
    }

    #[test]
    fn no_report_when_the_program_asked_for_none() {
        let (ctx, mut memory) = crate::win32::nt6::testing::x64();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.pid = 0x7A02;
            shared.error_mode = super::super::xp::SEM_NOGPFAULTERRORBOX;
        }
        let _ = memory.write_u32(0x2000, 0xC000_0005);
        report(&ctx, &mut memory, 0x2000, 0x3000);
        assert_eq!(take(0x7A02), None);
    }
}
