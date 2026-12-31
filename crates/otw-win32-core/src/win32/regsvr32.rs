//! REGSVR32.EXE, built in: `regsvr32 [/u] [/s] [/n] [/i[:cmdline]] dll...`
//! loads each DLL and calls its `DllRegisterServer` (`/u`:
//! `DllUnregisterServer`; `/i`: `DllInstall(TRUE, cmdline)` after it, or
//! `DllInstall(FALSE, cmdline)` before `DllUnregisterServer` with `/u`;
//! `/n`, only with `/i`: no `DllRegisterServer`). Installers register their
//! COM servers and proxy DLLs with it (Firefox's, its
//! `AccessibleMarshal.dll`).
//!
//! As Windows' regsvr32, it says how it went in a message box (`RegSvr32`)
//! unless `/s` (silent) is given (`/e`: failures only), and exits with
//! its codes: 0 done, 1 bad arguments, 2 OLE did not start, 3 the DLL did
//! not load, 4 it lacks the function, 5 the function failed.
//!
//! The process is as wide as the DLL it registers (`spawn::builtin_program_for`):
//! a 64-bit DLL is registered by a 64-bit regsvr32, as Windows' 32-bit
//! regsvr32 hands a 64-bit DLL to the 64-bit one.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::win32::{ApiContext, GuestMemory};

/// regsvr32's exit codes.
pub const OK: u32 = 0;
pub const FAIL_ARGS: u32 = 1;
pub const FAIL_OLE: u32 = 2;
pub const FAIL_LOAD: u32 = 3;
pub const FAIL_ENTRY: u32 = 4;
pub const FAIL_REG: u32 = 5;

const CAPTION: &[u8] = b"RegSvr32";
const CAPTION_TEXT: &str = "RegSvr32";
const MB_ICONERROR: u32 = 0x10;
const MB_ICONINFORMATION: u32 = 0x40;

pub const USAGE: &str = "Usage: regsvr32 [/u] [/n] [/s] [/i[:cmdline]] dllname\n\
/u - Unregister server\n\
/i - Call DllInstall passing it an optional [cmdline]; when it is used with /u, it calls dll uninstall\n\
/n - do not call DllRegisterServer; this option must be used with /i\n\
/s - Silent; display no message boxes";

/// What a command line asks for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Command {
    pub silent: bool,
    /// `/e`: no message when it went well.
    pub quiet_success: bool,
    pub unregister: bool,
    /// `/i[:cmdline]`: DllInstall, with this command line.
    pub install: Option<String>,
    /// `/n`: no DllRegisterServer (with `/i`).
    pub no_register: bool,
    pub dlls: Vec<String>,
}

/// A command line regsvr32 does not take: what it says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ArgError {
    NoDll,
    Unrecognized(String),
    /// `/n` without `/i`.
    NeedsInstall,
}

impl ArgError {
    pub fn text(&self) -> String {
        match self {
            ArgError::NoDll => format!("To register a module, you must provide a binary name.\n\n{USAGE}"),
            ArgError::Unrecognized(flag) => format!("Unrecognized flag: {flag}\n\n{USAGE}"),
            ArgError::NeedsInstall => format!("The /n flag must be used with the /i flag.\n\n{USAGE}"),
        }
    }
}

/// The words of a command line, quotes taken off (`/i:"a b"` is one word).
fn words(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let (mut quoted, mut started) = (false, false);
    for c in line.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            c if c.is_whitespace() && !quoted => {
                if started {
                    out.push(core::mem::take(&mut current));
                    started = false;
                }
            }
            c => {
                current.push(c);
                started = true;
            }
        }
    }
    if started {
        out.push(current);
    }
    out
}

/// The command line after the program's own name.
pub fn arguments(line: &str) -> &str {
    let line = line.trim_start();
    match line.strip_prefix('"') {
        Some(quoted) => quoted.split_once('"').map_or("", |(_, rest)| rest),
        None => line.split_once(char::is_whitespace).map_or("", |(_, rest)| rest),
    }
}

/// Parse regsvr32's arguments (without the program's own name).
pub fn parse(arguments: &str) -> Result<Command, ArgError> {
    let mut command = Command::default();
    for word in words(arguments) {
        let Some(flag) = word.strip_prefix('/').or_else(|| word.strip_prefix('-')) else {
            command.dlls.push(word);
            continue;
        };
        let lower = flag.to_ascii_lowercase();
        match lower.as_str() {
            "s" => command.silent = true,
            "u" => command.unregister = true,
            "n" => command.no_register = true,
            "e" => command.quiet_success = true,
            // The console flag of old versions: messages go to the box anyway.
            "c" => {}
            i if i == "i" || i.starts_with("i:") => {
                command.install = Some(flag.get(2..).unwrap_or("").to_string());
            }
            _ => return Err(ArgError::Unrecognized(word)),
        }
    }
    if command.no_register && command.install.is_none() {
        return Err(ArgError::NeedsInstall);
    }
    if command.dlls.is_empty() {
        return Err(ArgError::NoDll);
    }
    Ok(command)
}

/// The functions regsvr32 calls, in order, for `command`.
pub fn calls(command: &Command) -> Vec<&'static str> {
    let mut calls = Vec::new();
    if command.unregister {
        if command.install.is_some() {
            calls.push("DllInstall");
        }
        if !command.no_register {
            calls.push("DllUnregisterServer");
        }
    } else {
        if !command.no_register {
            calls.push("DllRegisterServer");
        }
        if command.install.is_some() {
            calls.push("DllInstall");
        }
    }
    calls
}

/// How registering one DLL went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Done,
    /// It did not load: the system error.
    NotLoaded(u32),
    /// It lacks this function.
    NoEntry(&'static str),
    /// This function failed with this HRESULT.
    Failed(&'static str, u32),
}

impl Outcome {
    pub fn exit_code(&self) -> u32 {
        match self {
            Outcome::Done => OK,
            Outcome::NotLoaded(_) => FAIL_LOAD,
            Outcome::NoEntry(_) => FAIL_ENTRY,
            Outcome::Failed(..) => FAIL_REG,
        }
    }

    /// What the message box says of `dll` (called as `calls` says).
    pub fn text(&self, dll: &str, calls: &[&str]) -> String {
        match self {
            Outcome::Done => format!("{} in {dll} succeeded.", calls.join(" and ")),
            Outcome::NotLoaded(error) => {
                let why = crate::win32::misc::system_message(*error).map_or_else(|| format!("Error {error}."), |text| text.to_string());
                format!(
                    "The module \"{dll}\" failed to load.\n\nMake sure the binary is stored at the specified path or debug it to check for problems with the binary or dependent .DLL files.\n\n{why}"
                )
            }
            Outcome::NoEntry(entry) => format!(
                "The module \"{dll}\" was loaded but the entry-point {entry} was not found.\n\nMake sure that \"{dll}\" is a valid DLL or OCX file and then try again."
            ),
            Outcome::Failed(entry, code) => format!(
                "The module \"{dll}\" was loaded but the call to {entry} failed with error code 0x{code:08x}.\n\nFor more information about this problem, search online using the error code as a search term."
            ),
        }
    }
}

/// The exit code for the DLLs' outcomes: the last failure's.
pub fn exit_code(outcomes: &[Outcome]) -> u32 {
    outcomes.iter().rev().map(Outcome::exit_code).find(|&code| code != OK).unwrap_or(OK)
}

/// The DLLs a command line names (the program's name first), for the
/// headers that say how wide a regsvr32 to run (`spawn`).
pub fn dlls_named(line: &str) -> Vec<String> {
    parse(arguments(line)).map(|command| command.dlls).unwrap_or_default()
}

/// Whether the DLL at `dll` is built for Windows NT (`unicode::needs_nt`:
/// its header asks for Windows 2000 or later, or it imports what only NT
/// has).
fn built_for_nt(ctx: &ApiContext, dll: &str) -> bool {
    crate::win32::crt::host_path_in(ctx, dll.as_bytes())
        .and_then(|host| std::fs::read(host).ok())
        .and_then(|bytes| crate::kernel::pe::PeImage::parse(bytes).ok())
        .is_some_and(|image| crate::win32::unicode::needs_nt(&image))
}

/// Register (or unregister) one DLL in this process.
fn register(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, command: &Command, calls: &[&'static str]) -> Outcome {
    // A 32-bit DLL built for Windows NT is registered by NT's 32-bit
    // regsvr32, under WOW64: it is told Windows 10 and sees the 32-bit
    // view of the registry (its CLSIDs go to `Classes\WOW6432Node`, #681),
    // not Windows 95's one view.
    if memory.ptr_size() == 4 && !ctx.shared.borrow().needs_nt && built_for_nt(ctx, dll) {
        ctx.shared.borrow_mut().needs_nt = true;
    }
    // (LOAD_WITH_ALTERED_SEARCH_PATH: its own folder first.)
    let module = match crate::win32::module::load_library(ctx, memory, dll, 8) {
        Ok(module) => module,
        Err(error) => return Outcome::NotLoaded(error),
    };
    // All of the functions first: none is called when one is missing.
    let mut functions = Vec::new();
    for &entry in calls {
        match crate::win32::module::proc_address(ctx, memory, module, &ImportName::ByName(entry.into()), 0) {
            Some(function) => functions.push((entry, function)),
            None => return Outcome::NoEntry(entry),
        }
    }
    for (entry, function) in functions {
        let result = if entry == "DllInstall" {
            // DllInstall(BOOL install, LPCWSTR cmdline).
            let text = command.install.clone().unwrap_or_default();
            let units: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
            let at = ctx.shared.borrow_mut().heap.alloc(units.len() as u32).unwrap_or(0);
            let _ = memory.write_bytes(at, &units);
            let result = memory.call_guest_wide(function, &[u64::from(!command.unregister), u64::from(at)]);
            ctx.shared.borrow_mut().heap.free(at);
            result
        } else {
            memory.call_guest_wide(function, &[])
        };
        let hresult = result.unwrap_or(0x8000_4005) as u32;
        if trace() {
            eprintln!("[regsvr32] {entry} in {dll}: {hresult:#010x}");
        }
        if hresult & 0x8000_0000 != 0 {
            return Outcome::Failed(entry, hresult);
        }
    }
    Outcome::Done
}

fn trace() -> bool {
    std::env::var_os("OTW_TRACE_SETUP").is_some() || std::env::var_os("OTW_TRACE_THREADS").is_some()
}

/// Run regsvr32 with the command line (its program name first); the exit
/// code.
pub fn run(ctx: &ApiContext, memory: &mut dyn GuestMemory, line: &str) -> u32 {
    if trace() {
        eprintln!("[regsvr32] {line}");
    }
    let command = match parse(arguments(line)) {
        Ok(command) => command,
        Err(error) => {
            // (Silent only once /s was read: a bad command line says so.)
            if !arguments(line).split_whitespace().any(|w| w.eq_ignore_ascii_case("/s") || w.eq_ignore_ascii_case("-s")) {
                crate::win32::dlls::registry::message_box_text(ctx, memory, 0, &error.text(), CAPTION_TEXT, MB_ICONERROR);
            }
            return FAIL_ARGS;
        }
    };
    let ole = crate::win32::dispatch_with_memory(ctx, memory, "ole32.dll", &ImportName::ByName("OleInitialize".into()), &[0], 0);
    if ole.is_some_and(|o| o.value & 0x8000_0000 != 0) {
        if !command.silent {
            crate::win32::dlls::registry::message_box_ansi(ctx, memory, 0, b"OleInitialize failed.", CAPTION, MB_ICONERROR);
        }
        return FAIL_OLE;
    }
    let calls = calls(&command);
    let mut outcomes = Vec::new();
    for dll in &command.dlls {
        let outcome = register(ctx, memory, dll, &command, &calls);
        let show = !command.silent && !(command.quiet_success && outcome == Outcome::Done);
        if show {
            let icon = if outcome == Outcome::Done { MB_ICONINFORMATION } else { MB_ICONERROR };
            // (A DLL's Polish name whole, #714.)
            crate::win32::dlls::registry::message_box_text(ctx, memory, 0, &outcome.text(dll, &calls), CAPTION_TEXT, icon);
        }
        outcomes.push(outcome);
    }
    crate::win32::registry::flush();
    exit_code(&outcomes)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn a_dll_built_for_windows_nt_is_registered_as_windows_nt_s_regsvr32_does() {
        // LibreOffice's spsupp_x86.dll (#681): built for Windows NT, its
        // CLSIDs written by a 32-bit regsvr32 belong in the 32-bit view.
        let root = crate::win32::crt::TestDir::drive("regsvr32-nt").kept();
        std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
        std::fs::create_dir_all(root.join("lib")).unwrap();
        let old = crate::kernel::resources::testing::image_with(false, &[]);
        let mut nt = old.clone();
        let pe = u32::from_le_bytes(nt[0x3C..0x40].try_into().unwrap()) as usize;
        // MajorSubsystemVersion 6.
        nt[pe + 24 + 48..pe + 24 + 50].copy_from_slice(&6u16.to_le_bytes());
        std::fs::write(root.join("lib").join("old.dll"), &old).unwrap();
        std::fs::write(root.join("lib").join("nt.dll"), &nt).unwrap();
        let ctx = ApiContext::default();
        assert!(built_for_nt(&ctx, "C:\\lib\\nt.dll"));
        assert!(!built_for_nt(&ctx, "C:\\lib\\old.dll"), "a Windows 95 one");
        assert!(!built_for_nt(&ctx, "C:\\lib\\none.dll"), "not there");
        // Its registration runs as Windows NT's: the process needs NT
        // from then on (whether the DLL then loads or not).
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        let command = parse("/s C:\\lib\\nt.dll").unwrap();
        let _ = register(&ctx, &mut memory, "C:\\lib\\nt.dll", &command, &calls(&command));
        assert!(ctx.shared.borrow().needs_nt);
        let ctx = ApiContext::default();
        let _ = register(&ctx, &mut memory, "C:\\lib\\old.dll", &command, &calls(&command));
        assert!(!ctx.shared.borrow().needs_nt, "a Windows 95 DLL's: Windows 95's");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_arguments_come_after_the_program() {
        assert_eq!(arguments(r#""C:\WINDOWS\SYSTEM\regsvr32.exe" /s "C:\Firefox\AccessibleMarshal.dll""#).trim(), r#"/s "C:\Firefox\AccessibleMarshal.dll""#);
        assert_eq!(arguments("regsvr32 x.dll"), "x.dll");
        assert_eq!(arguments("regsvr32"), "");
    }

    #[test]
    fn flags_and_dlls() {
        let c = parse(r#"/s "C:\Program Files\App\a.dll""#).unwrap();
        assert!(c.silent && !c.unregister && c.install.is_none());
        assert_eq!(c.dlls, ["C:\\Program Files\\App\\a.dll"]);
        let c = parse("-U /S a.dll b.ocx").unwrap();
        assert!(c.silent && c.unregister);
        assert_eq!(c.dlls, ["a.dll", "b.ocx"]);
        let c = parse(r#"/i:"user setup" /n x.dll"#).unwrap();
        assert_eq!(c.install.as_deref(), Some("user setup"));
        assert!(c.no_register);
        let c = parse("/i x.dll").unwrap();
        assert_eq!(c.install.as_deref(), Some(""));
        let c = parse("/e x.dll").unwrap();
        assert!(c.quiet_success && !c.silent);
    }

    #[test]
    fn bad_command_lines() {
        assert_eq!(parse(""), Err(ArgError::NoDll));
        assert_eq!(parse("/s"), Err(ArgError::NoDll));
        assert_eq!(parse("/x a.dll"), Err(ArgError::Unrecognized("/x".into())));
        assert_eq!(parse("/n a.dll"), Err(ArgError::NeedsInstall));
        assert!(ArgError::NoDll.text().starts_with("To register a module, you must provide a binary name."));
        assert!(ArgError::Unrecognized("/x".into()).text().contains("Usage: regsvr32"));
    }

    #[test]
    fn the_functions_called_in_order() {
        let c = |line: &str| calls(&parse(line).unwrap());
        assert_eq!(c("a.dll"), ["DllRegisterServer"]);
        assert_eq!(c("/u a.dll"), ["DllUnregisterServer"]);
        assert_eq!(c("/i a.dll"), ["DllRegisterServer", "DllInstall"]);
        assert_eq!(c("/i /n a.dll"), ["DllInstall"]);
        assert_eq!(c("/u /i:x a.dll"), ["DllInstall", "DllUnregisterServer"]);
        assert_eq!(c("/u /i /n a.dll"), ["DllInstall"]);
    }

    #[test]
    fn exit_codes_as_windows_has_them() {
        assert_eq!(exit_code(&[]), 0);
        assert_eq!(exit_code(&[Outcome::Done]), 0);
        assert_eq!(Outcome::NotLoaded(126).exit_code(), 3);
        assert_eq!(Outcome::NoEntry("DllRegisterServer").exit_code(), 4);
        assert_eq!(Outcome::Failed("DllRegisterServer", 0x8007_0005).exit_code(), 5);
        // The last failure's, when several DLLs are named.
        assert_eq!(exit_code(&[Outcome::NotLoaded(2), Outcome::Done, Outcome::NoEntry("DllInstall"), Outcome::Done]), 4);
    }

    #[test]
    fn what_the_message_box_says() {
        let dll = "C:\\Firefox\\AccessibleMarshal.dll";
        assert_eq!(Outcome::Done.text(dll, &["DllRegisterServer"]), "DllRegisterServer in C:\\Firefox\\AccessibleMarshal.dll succeeded.");
        assert_eq!(Outcome::Done.text("a.dll", &["DllRegisterServer", "DllInstall"]), "DllRegisterServer and DllInstall in a.dll succeeded.");
        let text = Outcome::NotLoaded(126).text("a.dll", &[]);
        assert!(text.starts_with("The module \"a.dll\" failed to load.") && text.ends_with("The specified module could not be found."), "{text}");
        assert!(Outcome::NoEntry("DllRegisterServer").text("a.dll", &[]).contains("entry-point DllRegisterServer was not found"));
        assert!(Outcome::Failed("DllRegisterServer", 0x8007_0005).text("a.dll", &[]).contains("failed with error code 0x80070005"));
    }

    #[test]
    fn the_dlls_a_command_line_names() {
        assert_eq!(dlls_named(r#""C:\WINDOWS\SYSTEM\regsvr32.exe" /s "C:\Firefox\AccessibleMarshal.dll""#), ["C:\\Firefox\\AccessibleMarshal.dll"]);
        assert!(dlls_named("regsvr32 /x").is_empty());
    }
}
