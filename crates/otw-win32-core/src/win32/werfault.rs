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
//! EXCEPTION_EXECUTE_HANDLER): crash reporters do their own.
//!
//! WER's settings are read as Windows reads them (#487), from
//! `HKLM` and `HKCU\SOFTWARE\Microsoft\Windows\Windows Error Reporting`:
//! `Disabled` (no report: no dialog; dumps only where LocalDumps asks for
//! them), `DontShowUI` (the dump, no dialog), `ExcludedApplications`
//! (WerAddExcludedApplication's list: neither), and `LocalDumps` (and its
//! `LocalDumps\<program.exe>` key, which wins): `DumpFolder`, `DumpCount`
//! (the oldest dumps in the folder are deleted past it, 10 by default) and
//! `DumpType` (0 custom, 1 mini, 2 full: every dump OTW writes is a mini
//! dump with the faulting thread's stack). Unlike Windows, which keeps
//! local dumps only once a LocalDumps key exists, OTW keeps them by
//! default, in `%LOCALAPPDATA%\CrashDumps`. A program's WerSetFlags
//! (WER_FAULT_REPORTING_NO_UI) takes the dialog away too. The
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
    /// Whether to show the dialog (not with DontShowUI, WER's Disabled
    /// or the program's WER_FAULT_REPORTING_NO_UI).
    pub ui: bool,
}

/// WER's key under HKLM and HKCU.
pub const WER_KEY: &str = "SOFTWARE\\Microsoft\\Windows\\Windows Error Reporting";

/// WerSetFlags' WER_FAULT_REPORTING_NO_UI.
pub const NO_UI: u32 = 0x20;

/// What WER's settings say about a crash of one program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    /// No report at all (`Disabled`).
    pub disabled: bool,
    /// No dialog (`DontShowUI`).
    pub dont_show_ui: bool,
    /// The program is in `ExcludedApplications`: no report, no dump.
    pub excluded: bool,
    /// LocalDumps' folder (guest path, environment variables expanded),
    /// when it names one.
    pub folder: Option<String>,
    /// How many dumps the folder keeps (`DumpCount`, 10 by default).
    pub count: u32,
    /// `DumpType`: 0 custom, 1 mini (the default), 2 full.
    pub kind: u32,
    /// A LocalDumps key is there (machine-wide or the program's own).
    pub local_dumps: bool,
}

/// A DWORD value.
fn dword(path: &str, value: &str) -> Option<u32> {
    match crate::win32::registry::query(path, value)? {
        (4, data) if data.len() >= 4 => Some(u32::from_le_bytes([data[0], data[1], data[2], data[3]])),
        _ => None,
    }
}

/// A string value (REG_SZ or REG_EXPAND_SZ).
fn text(path: &str, value: &str) -> Option<String> {
    match crate::win32::registry::query(path, value)? {
        (1 | 2, data) => Some(String::from_utf8_lossy(&data).trim_end_matches('\0').to_string()),
        _ => None,
    }
}

/// WER's settings for `program` (its file name), with `expand` for
/// `%NAME%` in the dump folder.
pub fn settings(program: &str, expand: &dyn Fn(&str) -> String) -> Settings {
    let roots = ["HKEY_LOCAL_MACHINE", "HKEY_CURRENT_USER"];
    let on = |value: &str| roots.iter().any(|root| dword(&format!("{root}\\{WER_KEY}"), value).is_some_and(|v| v != 0));
    let excluded = roots.iter().any(|root| {
        crate::win32::registry::values(&format!("{root}\\{WER_KEY}\\ExcludedApplications"))
            .iter()
            .any(|(name, _, _)| name.eq_ignore_ascii_case(program))
    });
    // The program's own LocalDumps key wins over the machine's.
    let machine = format!("HKEY_LOCAL_MACHINE\\{WER_KEY}\\LocalDumps");
    let own = format!("{machine}\\{program}");
    let keys: Vec<&str> = [own.as_str(), machine.as_str()].into_iter().filter(|key| crate::win32::registry::key_exists(key)).collect();
    let pick = |value: &str| keys.iter().find_map(|key| dword(key, value));
    Settings {
        disabled: on("Disabled"),
        dont_show_ui: on("DontShowUI"),
        excluded,
        folder: keys.iter().find_map(|key| text(key, "DumpFolder")).filter(|f| !f.is_empty()).map(|f| expand(&f)),
        count: pick("DumpCount").unwrap_or(10),
        kind: pick("DumpType").unwrap_or(1),
        local_dumps: !keys.is_empty(),
    }
}

/// The dumps to delete from a folder holding `dumps` (name, when written)
/// so that, with the one about to be written, it keeps `count`: the
/// oldest first. A count of 0 keeps them all, as a DumpCount of 0 is
/// taken as no limit by OTW (Windows' smallest is 1).
pub fn over_count(dumps: &[(String, u64)], count: u32) -> Vec<String> {
    if count == 0 || dumps.len() < count as usize {
        return Vec::new();
    }
    let mut sorted: Vec<&(String, u64)> = dumps.iter().collect();
    sorted.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    sorted.iter().take(dumps.len() + 1 - count as usize).map(|(name, _)| name.clone()).collect()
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
    let settings = settings(&program, &|text| super::env::expand(ctx, text));
    if settings.excluded {
        return;
    }
    let flags = ctx.shared.borrow().nt6.wer.flags;
    // Disabled: no report, but LocalDumps' dumps where a key asks.
    let wants_dump = !settings.disabled || settings.local_dumps;
    let dump = (dumps_enabled() && wants_dump).then(|| write_dump(ctx, memory, &program, pid, record, context, &settings)).flatten();
    let ui = !settings.disabled && !settings.dont_show_ui && flags & NO_UI == 0;
    let crash = Crash { program, code, address, place, dump, ui };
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

/// The crash of process `pid` once it has ended with `exit_code`, if
/// the crash is what ended it: its exception's code is the exit code (as
/// the process's start-up frame ends it). A process that went on after
/// the report and ended itself otherwise, as DBGSTR.EXE does after
/// UnhandledExceptionFilter answered its C runtime's frame (#1434: it
/// exits 0, and Windows' DBGSTR32.EXE ran on to its end too, rtl1445.c
/// round 7, run 51360992826), was not ended by it: no crash (forgotten
/// all the same).
pub fn take_ended_by(pid: u32, exit_code: u32) -> Option<Crash> {
    take(pid).filter(|crash| crash.code == exit_code)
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

/// Write the minidump into LocalDumps' folder (making room as DumpCount
/// says); its guest path.
fn write_dump(ctx: &ApiContext, memory: &mut dyn GuestMemory, program: &str, pid: u32, record: u32, context: u32, settings: &Settings) -> Option<String> {
    let guest = match &settings.folder {
        Some(folder) => format!("{}\\{program}.{pid}.dmp", folder.trim_end_matches('\\')),
        None => {
            let local = super::env::get(ctx, "LOCALAPPDATA").unwrap_or_else(|| String::from("C:\\WINDOWS\\Local Settings\\Application Data"));
            dump_path(&local, program, pid)
        }
    };
    // (Written here, not through an open: the drive's own file, #933.)
    let host = super::crt::host_path_to_write(guest.as_bytes())?;
    let bytes = super::nt6::crash_dump(ctx, memory, record, context);
    if let Some(folder) = host.parent() {
        std::fs::create_dir_all(folder).ok()?;
        make_room(folder, settings.count);
    }
    std::fs::write(&host, bytes).ok()?;
    Some(guest)
}

/// Delete the oldest dumps in `folder` so that one more keeps `count`.
fn make_room(folder: &std::path::Path, count: u32) {
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    let dumps: Vec<(String, u64)> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let meta = entry.metadata().ok()?;
            if !meta.is_file() || !name.to_ascii_lowercase().ends_with(".dmp") {
                return None;
            }
            let when = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos() as u64);
            Some((name, when))
        })
        .collect();
    for name in over_count(&dumps, count) {
        let _ = std::fs::remove_file(folder.join(name));
    }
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
            ui: true,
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

    /// #1434: a process that went on after its crash was reported (its
    /// C runtime's frame ran its `__except`) and ended with another code
    /// was not ended by the crash; one ending with the exception's code
    /// was.
    #[test]
    fn a_crash_ended_the_process_only_when_it_ends_with_its_code() {
        // (Two test processes' own ids.)
        let (one, two) = (crate::win32::nt6::testing::x64().0, crate::win32::nt6::testing::x64().0);
        let (went_on, ended) = (one.shared.borrow().pid, two.shared.borrow().pid);
        assert_ne!(went_on, ended);
        CRASHES.lock().unwrap().push((went_on, crash()));
        CRASHES.lock().unwrap().push((ended, crash()));
        assert_eq!(take_ended_by(went_on, 0), None);
        assert_eq!(take(went_on), None, "forgotten all the same");
        assert_eq!(take_ended_by(ended, 0xC000_0005), Some(crash()));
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
            shared.program_path = b"C:\\OTW\\CRASH.EXE".to_vec();
        }
        ctx.modules.borrow_mut().push(crate::win32::LoadedModule { name: String::from("CRASH.EXE"), image_base: 0x40_0000, size: 0x1_0000, ..Default::default() });
        let _ = memory.write_u32(0x2000, 0xC000_0005);
        let _ = memory.write_bytes(0x2010, &0x40_1234u64.to_le_bytes());
        report(&ctx, &mut memory, 0x2000, 0x3000);
        // A second report (the filter's after the dispatcher's): the first stays.
        let _ = memory.write_u32(0x2000, 0x8000_0003);
        report(&ctx, &mut memory, 0x2000, 0x3000);
        let pid = ctx.shared.borrow().pid;
        let crash = take(pid).unwrap();
        assert_eq!((crash.program.as_str(), crash.code, crash.address), ("CRASH.EXE", 0xC000_0005, 0x40_1234));
        assert_eq!(crash.place.as_deref(), Some("CRASH.EXE+0x1234"));
        let dump = crash.dump.unwrap();
        assert!(dump.ends_with(&format!("\\CrashDumps\\CRASH.EXE.{pid}.dmp")), "{dump}");
        let host = crate::win32::crt::host_path(dump.as_bytes()).unwrap();
        assert_eq!(&std::fs::read(host).unwrap()[0..4], b"MDMP");
        assert_eq!(take(pid), None, "taken once");
    }

    /// A crash of CRASH.EXE in a test process: the state, its memory and
    /// its process id (the test process's own, so that no other test's
    /// crash is taken in its place).
    fn crash_of() -> (ApiContext, crate::win32::nt6::testing::Sparse, u32) {
        let (ctx, mut memory) = crate::win32::nt6::testing::x64();
        ctx.shared.borrow_mut().program_path = b"C:\\OTW\\CRASH.EXE".to_vec();
        let _ = memory.write_u32(0x2000, 0xC000_0005);
        let pid = ctx.shared.borrow().pid;
        (ctx, memory, pid)
    }

    const MACHINE: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\Windows Error Reporting";

    #[test]
    fn local_dumps_settings_are_read_with_the_program_s_own_key_first() {
        let _drive = crate::win32::crt::TestDir::drive("werfault-settings");
        let plain = |t: &str| t.replace("%LOCALAPPDATA%", "C:\\Users\\Alice\\AppData\\Local");
        // Nothing set: Windows' defaults, no LocalDumps key.
        let none = settings("CRASH.EXE", &plain);
        assert_eq!(none, Settings { disabled: false, dont_show_ui: false, excluded: false, folder: None, count: 10, kind: 1, local_dumps: false });
        let local = format!("{MACHINE}\\LocalDumps");
        crate::win32::registry::set(&local, "DumpFolder", 2, b"%LOCALAPPDATA%\\Dumps");
        crate::win32::registry::set(&local, "DumpCount", 4, &3u32.to_le_bytes());
        crate::win32::registry::set(&local, "DumpType", 4, &2u32.to_le_bytes());
        let machine = settings("CRASH.EXE", &plain);
        assert_eq!(machine.folder.as_deref(), Some("C:\\Users\\Alice\\AppData\\Local\\Dumps"));
        assert_eq!((machine.count, machine.kind, machine.local_dumps), (3, 2, true));
        // The program's own key wins; what it leaves out comes from the machine's.
        crate::win32::registry::set(&format!("{local}\\CRASH.EXE"), "DumpCount", 4, &5u32.to_le_bytes());
        let own = settings("crash.exe", &plain);
        assert_eq!((own.count, own.kind), (5, 2));
        assert_eq!(own.folder, machine.folder);
        // DontShowUI and Disabled from either root.
        crate::win32::registry::set(&format!("HKEY_CURRENT_USER\\{WER_KEY}"), "DontShowUI", 4, &1u32.to_le_bytes());
        crate::win32::registry::set(MACHINE, "Disabled", 4, &0u32.to_le_bytes());
        let quiet = settings("CRASH.EXE", &plain);
        assert!(quiet.dont_show_ui && !quiet.disabled);
    }

    #[test]
    fn the_oldest_dumps_go_past_dump_count() {
        let dumps = |list: &[(&str, u64)]| list.iter().map(|(n, t)| (n.to_string(), *t)).collect::<Vec<_>>();
        let folder = dumps(&[("c.dmp", 30), ("a.dmp", 10), ("b.dmp", 20)]);
        // Three there, three kept: the oldest makes room for the new one.
        assert_eq!(over_count(&folder, 3), ["a.dmp"]);
        assert_eq!(over_count(&folder, 1), ["a.dmp", "b.dmp", "c.dmp"]);
        assert!(over_count(&folder, 4).is_empty());
        assert!(over_count(&folder, 0).is_empty(), "no limit");
        // Written at the same moment: by name.
        assert_eq!(over_count(&dumps(&[("y.dmp", 5), ("x.dmp", 5)]), 2), ["x.dmp"]);
    }

    #[test]
    fn a_dump_goes_to_local_dumps_folder_which_keeps_dump_count() {
        let _drive = crate::win32::crt::TestDir::drive("werfault-count");
        let local = format!("{MACHINE}\\LocalDumps");
        crate::win32::registry::set(&local, "DumpFolder", 1, b"C:\\Dumps");
        crate::win32::registry::set(&local, "DumpCount", 4, &2u32.to_le_bytes());
        let folder = crate::win32::crt::host_path(b"C:\\Dumps").unwrap();
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("AAA.EXE.1.dmp"), b"MDMP").unwrap();
        std::fs::write(folder.join("notes.txt"), b"kept").unwrap();
        for _ in 0..2 {
            let (ctx, mut memory, pid) = crash_of();
            report(&ctx, &mut memory, 0x2000, 0x3000);
            let crash = take(pid).unwrap();
            assert_eq!(crash.dump.as_deref(), Some(format!("C:\\Dumps\\CRASH.EXE.{pid}.dmp").as_str()));
            assert!(crash.ui);
        }
        let mut names: Vec<String> = std::fs::read_dir(&folder).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        assert_eq!(names.len(), 3, "{names:?}");
        assert!(names.contains(&"notes.txt".to_string()) && !names.contains(&"AAA.EXE.1.dmp".to_string()), "{names:?}");
    }

    #[test]
    fn dont_show_ui_no_ui_disabled_and_excluded_change_the_report() {
        let _drive = crate::win32::crt::TestDir::drive("werfault-ui");
        // DontShowUI: the dump, no dialog.
        crate::win32::registry::set(MACHINE, "DontShowUI", 4, &1u32.to_le_bytes());
        let (ctx, mut memory, pid) = crash_of();
        report(&ctx, &mut memory, 0x2000, 0x3000);
        let crash = take(pid).unwrap();
        assert!(!crash.ui && crash.dump.is_some());
        crate::win32::registry::delete_value(MACHINE, "DontShowUI");
        // The program's WerSetFlags(WER_FAULT_REPORTING_NO_UI).
        let (ctx, mut memory, pid) = crash_of();
        ctx.shared.borrow_mut().nt6.wer.flags = NO_UI;
        report(&ctx, &mut memory, 0x2000, 0x3000);
        assert!(!take(pid).unwrap().ui);
        // Disabled: no dialog and, without a LocalDumps key, no dump.
        crate::win32::registry::set(MACHINE, "Disabled", 4, &1u32.to_le_bytes());
        let (ctx, mut memory, pid) = crash_of();
        report(&ctx, &mut memory, 0x2000, 0x3000);
        let crash = take(pid).unwrap();
        assert!(!crash.ui && crash.dump.is_none());
        // ... with one, the dump.
        crate::win32::registry::create_key(&format!("{MACHINE}\\LocalDumps"));
        let (ctx, mut memory, pid) = crash_of();
        report(&ctx, &mut memory, 0x2000, 0x3000);
        assert!(take(pid).unwrap().dump.is_some());
        crate::win32::registry::delete_value(MACHINE, "Disabled");
        // Excluded (WerAddExcludedApplication): nothing at all.
        crate::win32::registry::set(&format!("{MACHINE}\\ExcludedApplications"), "crash.exe", 4, &1u32.to_le_bytes());
        let (ctx, mut memory, pid) = crash_of();
        report(&ctx, &mut memory, 0x2000, 0x3000);
        assert_eq!(take(pid), None);
    }

    #[test]
    fn no_report_when_the_program_asked_for_none() {
        let (ctx, mut memory) = crate::win32::nt6::testing::x64();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.error_mode = super::super::xp::SEM_NOGPFAULTERRORBOX;
        }
        let _ = memory.write_u32(0x2000, 0xC000_0005);
        report(&ctx, &mut memory, 0x2000, 0x3000);
        assert_eq!(take(ctx.shared.borrow().pid), None);
    }
}
