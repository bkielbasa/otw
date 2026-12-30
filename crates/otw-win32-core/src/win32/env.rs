//! The process environment: the variables Windows sets up (the Windows
//! folder, the temporary folder, the program files folder, for 64-bit
//! programs the NT ones such as `OS`, and the user's name and folders —
//! `USERNAME`, `USERPROFILE`, `APPDATA`, … — from the token), and those a
//! program sets. Host variables named `OTW_ENV_<NAME>` add `<NAME>`, to
//! pass settings to a guest (e.g. `OTW_ENV_MOZ_CRASHREPORTER_DISABLE=1`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::ApiContext;

#[derive(Clone, Debug, Default)]
pub struct State {
    vars: Option<Vec<(String, String)>>,
    /// The NT variables a 64-bit process has were added to the ones its
    /// parent gave.
    completed: bool,
}

/// Which environment a process gets, as the Windows it is told it runs
/// on sets it up (#653).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// A 32-bit program told Windows 95: Windows 95's variables (and a
    /// user's own name and folders, for a user with a profile).
    Windows95,
    /// A 32-bit program for Windows NT, under WOW64 (`unicode::needs_nt`).
    Wow64,
    /// A 64-bit program.
    X64,
}

impl Kind {
    fn of(shared: &crate::win32::SharedState) -> Self {
        if shared.x64 {
            Kind::X64
        } else if shared.needs_nt {
            Kind::Wow64
        } else {
            Kind::Windows95
        }
    }
}

/// The command interpreter a Windows 95 program is told of: OTW's
/// `SYSTEM` folder's, the 32-bit kind told Windows 95 for it.
pub const COMSPEC_95: (&str, &str) = ("COMSPEC", "C:\\WINDOWS\\SYSTEM\\CMD.EXE");

/// The command interpreter a program for Windows NT is told of, as 64-bit
/// Windows sets `ComSpec` up: `%SystemRoot%\system32\cmd.exe`, which a
/// 32-bit program's file system redirector turns into SysWOW64's 32-bit
/// cmd and a 64-bit program finds in `SYSTEM`, OTW's 64-bit System32
/// (#659). Windows 95's `C:\WINDOWS\SYSTEM\CMD.EXE` is OTW's 64-bit
/// System32 for such a program: a 32-bit one's `system()` got the 64-bit
/// command prompt.
pub const COMSPEC_NT: (&str, &str) = ("ComSpec", "C:\\WINDOWS\\system32\\cmd.exe");

/// A Windows 95 program's `PATH`: OTW's `SYSTEM` folder, the Windows
/// folder and its `COMMAND` folder.
pub const PATH_95: &str = "C:\\WINDOWS\\SYSTEM;C:\\WINDOWS;C:\\WINDOWS\\COMMAND";

/// A program for Windows NT's `PATH`, as 64-bit Windows 10 sets it up:
/// `%SystemRoot%\system32` first, which a 32-bit program's file system
/// redirector turns into SysWOW64 and where a 64-bit program's searches
/// find what is in `SYSTEM`, OTW's 64-bit System32 (#671). With Windows
/// 95's `C:\WINDOWS\SYSTEM` first (OTW's 64-bit System32 for such a
/// program, #535), a 32-bit program that ran `cmd.exe` found on its
/// `PATH` got the 64-bit command prompt. `SYSTEM` comes last, for the
/// searches that know nothing of System32 (OTW's command prompt's).
pub const PATH_NT: &str = "C:\\WINDOWS\\system32;C:\\WINDOWS;C:\\WINDOWS\\System32\\Wbem;C:\\WINDOWS\\SYSTEM";

/// A Windows 95 program's `PATH` as a program for Windows NT has it
/// (#671): Windows 95's default becomes Windows NT's; another that names
/// `SYSTEM` gets `%SystemRoot%\system32` before it, unless it has it.
fn path_for_nt(path: &str) -> String {
    if path.eq_ignore_ascii_case(PATH_95) {
        return PATH_NT.to_string();
    }
    let is = |dir: &str, folder: &str| dir.trim().trim_end_matches('\\').eq_ignore_ascii_case(folder);
    let dirs: Vec<&str> = path.split(';').collect();
    if dirs.iter().any(|dir| is(dir, "C:\\WINDOWS\\system32")) {
        return path.to_string();
    }
    match dirs.iter().position(|dir| is(dir, "C:\\WINDOWS\\SYSTEM")) {
        Some(at) => {
            let mut dirs = dirs;
            dirs.insert(at, "C:\\WINDOWS\\system32");
            dirs.join(";")
        }
        None => path.to_string(),
    }
}

/// `processors`: what the process is told of (`SharedState::processors`),
/// also as `NUMBER_OF_PROCESSORS` (#435).
///
/// A program for Windows NT, 32-bit or 64-bit, has all of Windows 10's
/// variables, its user's folders among them (`APPDATA`, `LOCALAPPDATA`,
/// `USERPROFILE`, ...): the legacy user's are its Windows 95 folders in
/// `C:\WINDOWS`, the ones the shell folders (SHGetFolderPath) name too.
/// Before #653 only a 64-bit process had them, and 32-bit IrfanView,
/// finding no `APPDATA`, kept its settings in `\IrfanView`, which did not
/// exist.
fn defaults(kind: Kind, machine: Machine, token: &crate::win32::security::Token, processors: u32) -> Vec<(String, String)> {
    let comspec = if kind == Kind::Windows95 { COMSPEC_95 } else { COMSPEC_NT };
    let mut vars: Vec<(String, String)> = [
        comspec,
        ("PATH", if kind == Kind::Windows95 { PATH_95 } else { PATH_NT }),
        ("PATHEXT", ".COM;.EXE;.BAT;.CMD"),
        ("PROMPT", "$p$g"),
        ("TEMP", "C:\\WINDOWS\\TEMP"),
        ("TMP", "C:\\WINDOWS\\TEMP"),
        ("windir", "C:\\WINDOWS"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    if kind != Kind::Windows95 {
        // The legacy user's folders (a user with a profile has their own,
        // below).
        let f = crate::win32::security::profile::Folders::legacy();
        let common = crate::win32::security::profile::LEGACY_COMMON_APPDATA;
        let all_users = crate::win32::security::profile::LEGACY_ALL_USERS;
        for (name, value) in [
            ("ALLUSERSPROFILE", all_users.to_string()),
            ("APPDATA", f.roaming.clone()),
            ("COMPUTERNAME", crate::win32::security::token::COMPUTER.to_string()),
            ("HOMEDRIVE", "C:".to_string()),
            ("HOMEPATH", f.profile.trim_start_matches("C:").to_string()),
            ("LOCALAPPDATA", f.local.clone()),
            ("NUMBER_OF_PROCESSORS", processors.clamp(1, 64).to_string()),
            ("OS", "Windows_NT".to_string()),
            ("ProgramData", common.to_string()),
            ("SystemDrive", "C:".to_string()),
            ("SystemRoot", "C:\\WINDOWS".to_string()),
            ("USERDOMAIN", crate::win32::security::token::COMPUTER.to_string()),
            ("USERNAME", "User".to_string()),
            ("USERPROFILE", f.profile.clone()),
        ] {
            vars.push((name.to_string(), value));
        }
        program_files(&mut vars, kind == Kind::Wow64, machine);
        architecture(&mut vars, kind == Kind::Wow64, machine);
        // The machine's processor, the same for every program (#1345,
        // #1346).
        for (name, value) in crate::win32::processor::variables(machine.arm64) {
            vars.push((name.to_string(), value));
        }
    }
    // A user's own name and folders (the legacy user keeps Windows 95's).
    if let Some(user) = crate::win32::security::profile::environment(token) {
        for (name, value) in user {
            vars.retain(|(k, _)| !k.eq_ignore_ascii_case(name));
            vars.push((name.to_string(), value));
        }
    }
    // An AppContainer's process: its own temporary and local folders.
    app_container_folders(&mut vars, token);
    host_variables(&mut vars, std::env::vars());
    vars
}

/// The host's `OTW_ENV_<NAME>` variables (`host`: every host variable)
/// set `<NAME>` for the guest, in place of one of that name in any case;
/// the host's other variables stay the host's.
fn host_variables(vars: &mut Vec<(String, String)>, host: impl Iterator<Item = (String, String)>) {
    for (key, value) in host {
        if let Some(name) = key.strip_prefix("OTW_ENV_") {
            vars.retain(|(k, _)| !k.eq_ignore_ascii_case(name));
            vars.push((name.to_string(), value));
        }
    }
}

/// The machine a process's processor variables name (#1339).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Machine {
    /// The program is an ARM64 one.
    arm64_program: bool,
    /// The machine is an ARM64 one (`SharedState::native_machine`).
    arm64: bool,
}

impl Machine {
    /// This kernel's machine, for a program of its own kind.
    const KERNEL: Machine = Machine { arm64_program: crate::win32::SharedState::KERNEL_ARM64, arm64: crate::win32::SharedState::KERNEL_ARM64 };

    fn of(shared: &crate::win32::SharedState) -> Self {
        Machine { arm64_program: shared.arm64, arm64: shared.native_machine() == crate::kernel::pe::IMAGE_FILE_MACHINE_ARM64 }
    }

    /// The machine's name in `PROCESSOR_ARCHITEW6432`.
    fn native(self) -> &'static str {
        if self.arm64 { "ARM64" } else { "AMD64" }
    }
}

/// The processor variables 64-bit Windows gives a process: its own to a
/// 64-bit one (`ARM64` to an ARM64 program, `AMD64` to an x64 one, on
/// Windows on ARM too); `x86` to a 32-bit one under WOW64 (`wow64`), with
/// the machine's own in `PROCESSOR_ARCHITEW6432` (`ARM64` on Windows on
/// ARM, testdata/arch1339-windows.txt), whatever its parent had.
fn architecture(vars: &mut Vec<(String, String)>, wow64: bool, machine: Machine) {
    vars.retain(|(k, _)| !k.eq_ignore_ascii_case("PROCESSOR_ARCHITECTURE") && !k.eq_ignore_ascii_case("PROCESSOR_ARCHITEW6432"));
    if wow64 {
        vars.push(("PROCESSOR_ARCHITECTURE".to_string(), "x86".to_string()));
        vars.push(("PROCESSOR_ARCHITEW6432".to_string(), machine.native().to_string()));
    } else {
        let own = if machine.arm64_program { "ARM64" } else { "AMD64" };
        vars.push(("PROCESSOR_ARCHITECTURE".to_string(), own.to_string()));
    }
}

/// A process in an AppContainer has `TEMP`, `TMP` and `LOCALAPPDATA` in
/// its package's profile folder, as CreateProcess sets them up for one
/// on Windows (whatever environment its parent gave it).
fn app_container_folders(vars: &mut Vec<(String, String)>, token: &crate::win32::security::Token) {
    let Some(folders) = crate::win32::security::app_container::environment(token) else {
        return;
    };
    if std::env::var_os("OTW_TRACE_ACCESS").is_some() {
        let listed: Vec<String> = folders.iter().map(|(name, value)| format!("{name}={value}")).collect();
        eprintln!("[access] AppContainer environment: {}", listed.join(" "));
    }
    for (name, value) in folders {
        vars.retain(|(k, _)| !k.eq_ignore_ascii_case(name));
        vars.push((name.to_string(), value));
    }
}

/// The program files variables 64-bit Windows gives a process: a 32-bit
/// one under WOW64 (`wow64`) has the (x86) folders as `ProgramFiles` and
/// `CommonProgramFiles`, a 64-bit one the 64-bit folders, whatever its
/// parent had (#483). Windows on ARM names its 32-bit ARM programs'
/// folders too, `ProgramFiles(Arm)` and `CommonProgramFiles(Arm)`, to
/// every process (testdata/arch1339-windows.txt).
fn program_files(vars: &mut Vec<(String, String)>, wow64: bool, machine: Machine) {
    let x86 = crate::win32::PROGRAM_FILES_X86;
    let x64 = crate::win32::PROGRAM_FILES;
    let common = |folder: &str| format!("{folder}\\Common Files");
    let (files, common_files) = if wow64 { (x86.to_string(), common(x86)) } else { (x64.to_string(), common(x64)) };
    let mut set = vec![
        ("ProgramFiles", files),
        ("ProgramFiles(x86)", x86.to_string()),
        ("ProgramW6432", x64.to_string()),
        ("CommonProgramFiles", common_files),
        ("CommonProgramFiles(x86)", common(x86)),
        ("CommonProgramW6432", common(x64)),
    ];
    if machine.arm64 {
        set.push(("ProgramFiles(Arm)", PROGRAM_FILES_ARM.to_string()));
        set.push(("CommonProgramFiles(Arm)", common(PROGRAM_FILES_ARM)));
    }
    for (name, value) in set {
        vars.retain(|(k, _)| !k.eq_ignore_ascii_case(name));
        vars.push((name.to_string(), value));
    }
}

/// Windows on ARM's folder for 32-bit ARM programs.
const PROGRAM_FILES_ARM: &str = "C:\\Program Files (Arm)";

fn with<R>(ctx: &ApiContext, f: impl FnOnce(&mut Vec<(String, String)>) -> R) -> R {
    let (kind, machine, token, processors, fresh, program) = {
        let shared = ctx.shared.borrow();
        let fresh = shared.env.vars.is_none();
        let program = if fresh { String::from_utf8_lossy(&shared.program_path).into_owned() } else { String::new() };
        (Kind::of(&shared), Machine::of(&shared), shared.token.clone(), shared.processors, fresh, program)
    };
    let (x64, wow64) = (kind == Kind::X64, kind == Kind::Wow64);
    // A program started with no environment given (by the shell, as
    // Explorer starts one through ShellExecuteEx): the folders its App
    // Paths key names come first on PATH (#581).
    let first = fresh.then(|| {
        let mut vars = defaults(kind, machine, &token, processors);
        if !program.is_empty() {
            if let Some((_, path)) = vars.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case("PATH")) {
                *path = crate::win32::assoc::app_path_env(&program, path, &token.hkcu().join("\\"));
            }
        }
        vars
    });
    let mut shared = ctx.shared.borrow_mut();
    let state = &mut shared.env;
    let given = state.vars.is_some();
    let vars = state.vars.get_or_insert_with(|| first.unwrap_or_else(|| defaults(kind, machine, &token, processors)));
    if !state.completed && (wow64 || (x64 && given && vars.iter().any(|(k, _)| k.eq_ignore_ascii_case("ProgramFiles")))) {
        // As 64-bit Windows sets them up for a 32-bit process, and back
        // for a 64-bit one a 32-bit process starts.
        program_files(vars, wow64, machine);
    }
    if (x64 || wow64) && given && !state.completed {
        // A program for Windows NT started from a Windows 95 one (OTW's
        // command prompt keeps Windows 95's variables) has the NT ones
        // all the same, as every process on Windows does: .NET's
        // application host finds the runtime in %ProgramFiles%\dotnet,
        // IrfanView its settings in %APPDATA% (#653).
        let windows_95: Vec<String> = defaults(Kind::Windows95, machine, &token, processors).into_iter().map(|(k, _)| k).collect();
        for (name, value) in defaults(kind, machine, &token, processors) {
            let nt_only = !windows_95.iter().any(|k| k.eq_ignore_ascii_case(&name));
            if nt_only && !vars.iter().any(|(k, _)| k.eq_ignore_ascii_case(&name)) {
                vars.push((name, value));
            }
        }
        // Its processor, whatever its parent's was (#535: a 64-bit
        // command prompt a 32-bit program starts says AMD64).
        architecture(vars, wow64, machine);
        // Windows 95's command interpreter is the 64-bit one for it: the
        // one in System32 (#659).
        if let Some((name, value)) = vars.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case(COMSPEC_95.0)) {
            if value.eq_ignore_ascii_case(COMSPEC_95.1) {
                (*name, *value) = (COMSPEC_NT.0.to_string(), COMSPEC_NT.1.to_string());
            }
        }
        // And its system folder on PATH is System32 (#671).
        if let Some((_, value)) = vars.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case("PATH")) {
            *value = path_for_nt(value);
        }
    }
    state.completed = true;
    f(vars)
}

/// A variable's value (names ignore case).
pub fn get(ctx: &ApiContext, name: &str) -> Option<String> {
    with(ctx, |vars| vars.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone()))
}

/// Set a variable, or remove it with `None`.
pub fn set(ctx: &ApiContext, name: &str, value: Option<&str>) {
    with(ctx, |vars| {
        vars.retain(|(k, _)| !k.eq_ignore_ascii_case(name));
        if let Some(value) = value {
            vars.push((name.to_string(), value.to_string()));
        }
    });
    // What `getenv` answered without the process's lock stands no more
    // (#213).
    ctx.shared.borrow().heap.forget_getenv();
}

/// A variable as the C runtime's `getenv` finds it: `None` for the drives'
/// `=X:` ones, which its own table (`environ`) leaves out, as measured
/// (#1586, lbdir1566.c round 5: `getenv("=X:")` and no `environ` entry).
pub fn get_for_crt(ctx: &ApiContext, name: &str) -> Option<String> {
    if name.starts_with('=') {
        return None;
    }
    get(ctx, name)
}

/// The PATH `program` (a full path) starts with, for finding the DLLs it
/// imports: the one its parent gave it, else the shell's with its App
/// Paths folders first. The environment is not made by asking: what kind
/// of program it is (`Kind`) is not known before its DLLs are.
pub fn path_at_start(shared: &crate::win32::SharedState, program: &str) -> String {
    match &shared.env.vars {
        Some(vars) => vars.iter().find(|(k, _)| k.eq_ignore_ascii_case("PATH")).map(|(_, v)| v.clone()).unwrap_or_default(),
        None => crate::win32::assoc::app_path_env(program, PATH_NT, &shared.token.hkcu().join("\\")),
    }
}

/// Whether the process's environment is made yet (it is on its first use).
pub fn is_made(state: &State) -> bool {
    state.vars.is_some()
}

/// Each drive's current directory the process keeps, its `=X:` variables
/// (`=D:=D:\work`; names in any case): the drive's letter, a capital, and
/// the value (`crt::CurrentDirs`, #1586).
pub fn drive_directories(state: &State) -> Vec<(u8, Vec<u8>)> {
    let Some(vars) = &state.vars else { return Vec::new() };
    vars.iter()
        .filter_map(|(name, value)| {
            let name = name.as_bytes();
            (name.len() == 3 && name[0] == b'=' && name[1].is_ascii_alphabetic() && name[2] == b':').then(|| (name[1].to_ascii_uppercase(), value.as_bytes().to_vec()))
        })
        .collect()
}

/// The environment block: `name=value` strings, sorted by name.
pub fn block(ctx: &ApiContext) -> Vec<String> {
    let mut vars = with(ctx, |vars| vars.clone());
    vars.sort_by_key(|(k, _)| k.to_ascii_uppercase());
    vars.into_iter().map(|(k, v)| format!("{k}={v}")).collect()
}

/// The environment block a program `program` (a full path) that the
/// shell starts gets: this process's, with the folders the program's
/// `App Paths` key names (its `Path` value) first on `PATH`, as
/// `ShellExecuteEx` sets it up (#581).
pub fn block_for_program(ctx: &ApiContext, program: &str) -> Vec<String> {
    let hkcu = ctx.shared.borrow().token.hkcu().join("\\");
    let mut block = block(ctx);
    with_program_path(&mut block, program, &hkcu);
    block
}

/// [`block_for_program`]'s change to a block (`NAME=value` strings).
pub fn with_program_path(block: &mut Vec<String>, program: &str, hkcu: &str) {
    let at = block.iter().position(|entry| entry.get(..5).is_some_and(|name| name.eq_ignore_ascii_case("PATH=")));
    let path = at.map(|i| block[i][5..].to_string()).unwrap_or_default();
    let changed = crate::win32::assoc::app_path_env(program, &path, hkcu);
    if changed == path {
        return;
    }
    match at {
        Some(i) => block[i] = format!("{}={changed}", &block[i][..4]),
        None => {
            block.push(format!("PATH={changed}"));
            block.sort_by_key(|entry| entry.split('=').next().unwrap_or("").to_ascii_uppercase());
        }
    }
}

/// The variables a program the user `token` starts from the shell has
/// (a 64-bit program's): for the shell's own use, such as `%USERPROFILE%`
/// typed in the Run dialog.
pub fn for_user(token: &crate::win32::security::Token) -> Vec<(String, String)> {
    defaults(Kind::X64, Machine::KERNEL, token, 1)
}

/// Replace `%NAME%` references with their values.
pub fn expand(ctx: &ApiContext, text: &str) -> String {
    expand_with(text, |name| get(ctx, name))
}

/// Replace `%NAME%` references with what `lookup` gives for each name;
/// a name it has nothing for stays as it is (`%NOPE%`), as on Windows.
pub fn expand_with(text: &str, lookup: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else {
            out.push_str(&rest[start..]);
            return out;
        };
        match lookup(&after[..end]) {
            Some(value) => out.push_str(&value),
            None => out.push_str(&rest[start..start + end + 2]),
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Replace the whole environment (a child given one by its parent),
/// with an AppContainer's own folders for a process in one.
pub fn set_given(state: &mut State, block: &[String], token: &crate::win32::security::Token) {
    set_all(state, block);
    if let Some(vars) = &mut state.vars {
        app_container_folders(vars, token);
    }
}

/// Replace the whole environment (a child given one by its parent).
pub fn set_all(state: &mut State, block: &[String]) {
    let vars = block
        .iter()
        .filter_map(|entry| {
            // Entries such as `=C:=C:\` start with the separator.
            let split = entry.char_indices().skip(1).find(|&(_, c)| c == '=').map(|(i, _)| i)?;
            Some((entry[..split].to_string(), entry[split + 1..].to_string()))
        })
        .collect();
    state.vars = Some(vars);
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::security::{Sid, Token};

    /// `OTW_ENV_<NAME>` on the host (#910; the pre-release tests pass
    /// MOZ_CRASHREPORTER_DISABLE and DOTNET_STARTUP_HOOKS so): the guest
    /// has `<NAME>`, once, whatever case it had it in before; the host's
    /// other variables, and the prefix alone in the middle of a name, give
    /// it nothing.
    #[test]
    fn host_variables_named_otw_env_are_the_guests() {
        let pair = |k: &str, v: &str| (k.to_string(), v.to_string());
        let mut vars = vec![pair("Path", "C:\\WINDOWS"), pair("TEMP", "C:\\TEMP")];
        let host = vec![pair("HOME", "/home/me"), pair("OTW_ENV_MOZ_CRASHREPORTER_DISABLE", "1"), pair("OTW_ENV_PATH", "C:\\bin"), pair("NOT_OTW_ENV_X", "2"), pair("OTW_TRACE_API", "1")];
        host_variables(&mut vars, host.into_iter());
        assert_eq!(vars, [pair("TEMP", "C:\\TEMP"), pair("MOZ_CRASHREPORTER_DISABLE", "1"), pair("PATH", "C:\\bin")]);
    }

    /// Firefox's App Paths key names its folder for its PATH (#581): a
    /// program the shell starts gets it first, and the block ShellExecute
    /// hands the program it starts has it too.
    #[test]
    fn a_program_the_shell_starts_has_its_app_paths_folders_on_path() {
        let _drive = crate::win32::crt::TestDir::drive("env-apppaths");
        let key = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths\\firefox.exe";
        crate::win32::registry::set_string(key, "", b"C:\\Program Files\\Mozilla Firefox\\firefox.exe");
        crate::win32::registry::set_string(key, "Path", b"C:\\Program Files\\Mozilla Firefox");
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().program_path = b"C:\\Program Files\\Mozilla Firefox\\firefox.exe".to_vec();
        assert_eq!(get(&ctx, "PATH").as_deref(), Some("C:\\Program Files\\Mozilla Firefox;C:\\WINDOWS\\SYSTEM;C:\\WINDOWS;C:\\WINDOWS\\COMMAND"));
        // Another program has the PATH as it was.
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().program_path = b"C:\\WINDOWS\\NOTEPAD.EXE".to_vec();
        assert_eq!(get(&ctx, "PATH").as_deref(), Some("C:\\WINDOWS\\SYSTEM;C:\\WINDOWS;C:\\WINDOWS\\COMMAND"));
        let block = block_for_program(&ctx, "C:\\Program Files\\Mozilla Firefox\\firefox.exe");
        assert!(block.contains(&"PATH=C:\\Program Files\\Mozilla Firefox;C:\\WINDOWS\\SYSTEM;C:\\WINDOWS;C:\\WINDOWS\\COMMAND".to_string()), "{block:?}");
        // A block without PATH gets one, in its place.
        let mut bare = vec!["A=1".to_string(), "Z=2".to_string()];
        with_program_path(&mut bare, "C:\\Program Files\\Mozilla Firefox\\firefox.exe", "HKEY_USERS\\S-1-5-21-9");
        assert_eq!(bare, ["A=1", "PATH=C:\\Program Files\\Mozilla Firefox", "Z=2"]);
    }

    #[test]
    fn variables_expand_from_what_is_given() {
        let vars = for_user(&crate::win32::security::Token::legacy());
        let get = |name: &str| vars.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone());
        assert_eq!(expand_with("%windir%\\NOTEPAD.EXE", get), "C:\\WINDOWS\\NOTEPAD.EXE");
        assert_eq!(expand_with("%ProgramFiles%\\x %NOPE% 50%", get), "C:\\Program Files\\x %NOPE% 50%");
    }

    #[test]
    fn number_of_processors_is_the_count_the_process_is_told_of() {
        // As GetSystemInfo tells it (#435): .NET and others size their
        // pools by the variable.
        for (processors, told) in [(1, "1"), (8, "8"), (200, "64")] {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = true;
            ctx.shared.borrow_mut().processors = processors;
            assert_eq!(get(&ctx, "NUMBER_OF_PROCESSORS").as_deref(), Some(told));
            assert!(block(&ctx).contains(&format!("NUMBER_OF_PROCESSORS={told}")));
        }
        // A 64-bit program started from a 32-bit one gets it too.
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        ctx.shared.borrow_mut().processors = 4;
        set_all(&mut ctx.shared.borrow_mut().env, &["PATH=C:\\TOOLS".to_string()]);
        assert_eq!(get(&ctx, "NUMBER_OF_PROCESSORS").as_deref(), Some("4"));
    }

    #[test]
    fn a_user_gets_their_own_names_and_folders() {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().token = Token::user("Alice", Sid::new(5, &[21, 1, 2, 3, 1000]), false, "C:\\Users\\Alice", false);
        assert_eq!(get(&ctx, "username").as_deref(), Some("Alice"));
        assert_eq!(get(&ctx, "USERPROFILE").as_deref(), Some("C:\\Users\\Alice"));
        assert_eq!(get(&ctx, "APPDATA").as_deref(), Some("C:\\Users\\Alice\\AppData\\Roaming"));
        assert_eq!(get(&ctx, "TEMP").as_deref(), Some("C:\\Users\\Alice\\AppData\\Local\\Temp"));
        assert_eq!(expand(&ctx, "%HOMEDRIVE%%HOMEPATH%"), "C:\\Users\\Alice");
        // Windows 95's own variables stay.
        assert_eq!(get(&ctx, "windir").as_deref(), Some("C:\\WINDOWS"));
    }

    #[test]
    fn a_64_bit_program_started_from_a_32_bit_one_has_the_nt_variables() {
        // dotnet's application host (GHelper.exe) started from the
        // command prompt: it looks for the runtime in %ProgramFiles%.
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        set_all(&mut ctx.shared.borrow_mut().env, &["PATH=C:\\TOOLS".to_string(), "ProgramData=D:\\Data".to_string()]);
        assert_eq!(get(&ctx, "ProgramFiles").as_deref(), Some("C:\\Program Files"));
        assert_eq!(get(&ctx, "OS").as_deref(), Some("Windows_NT"));
        assert_eq!(get(&ctx, "PATH").as_deref(), Some("C:\\TOOLS"), "what it was given stays");
        assert_eq!(get(&ctx, "ProgramData").as_deref(), Some("D:\\Data"));
        assert_eq!(get(&ctx, "PATHEXT"), None, "Windows 95's own are not put back");
        // A variable it removes stays removed.
        set(&ctx, "ProgramFiles", None);
        assert_eq!(get(&ctx, "ProgramFiles"), None);
        // A 32-bit program keeps what it was given.
        let ctx = ApiContext::default();
        set_all(&mut ctx.shared.borrow_mut().env, &["PATH=C:\\TOOLS".to_string()]);
        assert_eq!(get(&ctx, "ProgramFiles"), None);
    }

    /// #483: a 32-bit program under WOW64 is told the (x86) program files
    /// folders, whatever its parent gave it; a 64-bit program the 64-bit
    /// ones, also when a 32-bit one starts it; a Windows 95 program none.
    #[test]
    fn a_wow64_program_has_the_x86_program_files_folders() {
        let x86 = |ctx: &ApiContext| {
            ctx.shared.borrow_mut().needs_nt = true;
        };
        let ctx = ApiContext::default();
        x86(&ctx);
        assert_eq!(get(&ctx, "ProgramFiles").as_deref(), Some("C:\\Program Files (x86)"));
        assert_eq!(get(&ctx, "CommonProgramFiles").as_deref(), Some("C:\\Program Files (x86)\\Common Files"));
        assert_eq!(get(&ctx, "ProgramFiles(x86)").as_deref(), Some("C:\\Program Files (x86)"));
        assert_eq!(get(&ctx, "ProgramW6432").as_deref(), Some("C:\\Program Files"));
        assert_eq!(get(&ctx, "CommonProgramW6432").as_deref(), Some("C:\\Program Files\\Common Files"));
        assert_eq!(expand(&ctx, "%ProgramFiles%\\App"), "C:\\Program Files (x86)\\App");
        // Started by a 64-bit program, with its variables.
        let ctx = ApiContext::default();
        x86(&ctx);
        set_all(&mut ctx.shared.borrow_mut().env, &["ProgramFiles=C:\\Program Files".to_string(), "PATH=C:\\TOOLS".to_string()]);
        assert_eq!(get(&ctx, "ProgramFiles").as_deref(), Some("C:\\Program Files (x86)"));
        assert_eq!(get(&ctx, "PATH").as_deref(), Some("C:\\TOOLS"));
        // What it sets later stays.
        set(&ctx, "ProgramFiles", Some("D:\\Apps"));
        assert_eq!(get(&ctx, "ProgramFiles").as_deref(), Some("D:\\Apps"));
        // A 64-bit program started by a 32-bit one.
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        set_all(&mut ctx.shared.borrow_mut().env, &["ProgramFiles=C:\\Program Files (x86)".to_string(), "CommonProgramFiles=C:\\Program Files (x86)\\Common Files".to_string()]);
        assert_eq!(get(&ctx, "ProgramFiles").as_deref(), Some("C:\\Program Files"));
        assert_eq!(get(&ctx, "CommonProgramFiles").as_deref(), Some("C:\\Program Files\\Common Files"));
        // A 64-bit program on its own.
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        assert_eq!(get(&ctx, "ProgramFiles").as_deref(), Some("C:\\Program Files"));
        assert_eq!(get(&ctx, "ProgramFiles(x86)").as_deref(), Some("C:\\Program Files (x86)"));
        // A Windows 95 program: Windows 95's variables.
        let ctx = ApiContext::default();
        assert_eq!(get(&ctx, "ProgramFiles"), None);
    }

    #[test]
    fn an_app_containers_process_has_its_temporary_folder_in_its_profile() {
        // #396: Firefox's CDM process (and the files it makes in %TEMP%)
        // lives in its package's AC folder, whether its parent gave it an
        // environment or not.
        use crate::win32::security::{app_container, sid, token::AppContainer};
        let moniker = "fx.sb.cdm.otw396env";
        let package = sid::app_container(moniker);
        app_container::register(&package, moniker);
        let alice = Token::user("Alice", Sid::new(5, &[21, 1, 2, 3, 1000]), false, "C:\\Users\\Alice", false);
        let lowbox = alice.lowbox(AppContainer { package: package.clone(), capabilities: Vec::new(), lpac: true });
        let ac = format!("C:\\Users\\Alice\\AppData\\Local\\Packages\\{moniker}\\AC");
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        ctx.shared.borrow_mut().token = lowbox.clone();
        assert_eq!(get(&ctx, "TEMP"), Some(format!("{ac}\\Temp")));
        assert_eq!(get(&ctx, "TMP"), Some(format!("{ac}\\Temp")));
        assert_eq!(get(&ctx, "LOCALAPPDATA"), Some(ac.clone()));
        assert_eq!(get(&ctx, "APPDATA").as_deref(), Some("C:\\Users\\Alice\\AppData\\Roaming"), "the rest stays");
        // Given its parent's environment.
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().token = lowbox.clone();
        set_given(&mut ctx.shared.borrow_mut().env, &["TEMP=C:\\Users\\Alice\\AppData\\Local\\Temp".to_string(), "PATH=C:\\X".to_string()], &lowbox);
        assert_eq!(get(&ctx, "TEMP"), Some(format!("{ac}\\Temp")));
        assert_eq!(get(&ctx, "PATH").as_deref(), Some("C:\\X"));
        // The user's own process keeps the user's.
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().token = alice;
        assert_eq!(get(&ctx, "TEMP").as_deref(), Some("C:\\Users\\Alice\\AppData\\Local\\Temp"));
        app_container::unregister(&package);
    }

    /// #653: 32-bit IrfanView (a program for Windows NT, under WOW64) of
    /// the legacy user found no APPDATA and saved its settings to
    /// `\\IrfanView`. Every program for Windows NT, 32-bit or 64-bit, has
    /// the user's whole environment, its folders the ones SHGetFolderPath
    /// names; only the processor and program files variables differ.
    #[test]
    fn a_program_for_windows_nt_has_the_users_whole_environment() {
        use crate::win32::security::profile::special_folder;
        for x64 in [false, true] {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = x64;
            ctx.shared.borrow_mut().needs_nt = true;
            ctx.shared.borrow_mut().processors = 4;
            let token = Token::legacy();
            ctx.shared.borrow_mut().token = token.clone();
            let get = |name: &str| get(&ctx, name);
            for (name, csidl) in [("APPDATA", 0x1A), ("LOCALAPPDATA", 0x1C), ("ProgramData", 0x23), ("USERPROFILE", 0x28)] {
                assert_eq!(get(name), special_folder(&token, csidl), "{name} (64-bit: {x64})");
            }
            assert_eq!(get("APPDATA").as_deref(), Some("C:\\WINDOWS\\Application Data"));
            assert_eq!(get("LOCALAPPDATA").as_deref(), Some("C:\\WINDOWS\\Local Settings\\Application Data"));
            assert_eq!(get("ProgramData").as_deref(), Some("C:\\WINDOWS\\All Users\\Application Data"));
            assert_eq!(get("ALLUSERSPROFILE").as_deref(), Some("C:\\WINDOWS\\All Users"));
            assert_eq!(get("USERPROFILE").as_deref(), Some("C:\\WINDOWS"));
            assert_eq!(expand(&ctx, "%HOMEDRIVE%%HOMEPATH%"), "C:\\WINDOWS");
            assert_eq!(get("TEMP").as_deref(), Some("C:\\WINDOWS\\TEMP"));
            assert_eq!(get("USERNAME").as_deref(), Some("User"));
            assert_eq!(get("USERDOMAIN").as_deref(), Some("OTW"));
            assert_eq!(get("OS").as_deref(), Some("Windows_NT"));
            assert_eq!(get("SystemRoot").as_deref(), Some("C:\\WINDOWS"));
            assert_eq!(get("NUMBER_OF_PROCESSORS").as_deref(), Some("4"));
            assert_eq!(get("PATHEXT").as_deref(), Some(".COM;.EXE;.BAT;.CMD"));
            if x64 {
                assert_eq!(get("PROCESSOR_ARCHITECTURE").as_deref(), Some("AMD64"));
                assert_eq!(get("PROCESSOR_ARCHITEW6432"), None);
                assert_eq!(get("ProgramFiles").as_deref(), Some("C:\\Program Files"));
            } else {
                assert_eq!(get("PROCESSOR_ARCHITECTURE").as_deref(), Some("x86"));
                assert_eq!(get("PROCESSOR_ARCHITEW6432").as_deref(), Some("AMD64"));
                assert_eq!(get("ProgramFiles").as_deref(), Some("C:\\Program Files (x86)"));
            }
        }
        // A user with a profile: their own folders, 32-bit or not.
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().needs_nt = true;
        ctx.shared.borrow_mut().token = Token::user("Alice", Sid::new(5, &[21, 1, 2, 3, 1000]), false, "C:\\Users\\Alice", false);
        assert_eq!(get(&ctx, "APPDATA").as_deref(), Some("C:\\Users\\Alice\\AppData\\Roaming"));
        assert_eq!(get(&ctx, "OS").as_deref(), Some("Windows_NT"));
    }

    /// A program for Windows NT given a Windows 95 program's environment
    /// (OTW's command prompt's) gets the NT variables it lacks; each kind
    /// gets its own processor variables whatever its parent had (#535: a
    /// 64-bit command prompt started from a 32-bit one says AMD64).
    #[test]
    fn a_program_for_windows_nt_completes_what_it_was_given() {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().needs_nt = true;
        set_all(&mut ctx.shared.borrow_mut().env, &["PATH=C:\\TOOLS".to_string(), "TEMP=D:\\T".to_string()]);
        assert_eq!(get(&ctx, "APPDATA").as_deref(), Some("C:\\WINDOWS\\Application Data"));
        assert_eq!(get(&ctx, "TEMP").as_deref(), Some("D:\\T"), "what it was given stays");
        assert_eq!(get(&ctx, "PROCESSOR_ARCHITECTURE").as_deref(), Some("x86"));
        let wow64 = block(&ctx);
        // Its block, given to a 64-bit program.
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        set_all(&mut ctx.shared.borrow_mut().env, &wow64);
        assert_eq!(get(&ctx, "PROCESSOR_ARCHITECTURE").as_deref(), Some("AMD64"));
        assert_eq!(get(&ctx, "PROCESSOR_ARCHITEW6432"), None);
        assert_eq!(get(&ctx, "ProgramFiles").as_deref(), Some("C:\\Program Files"));
        assert_eq!(get(&ctx, "TEMP").as_deref(), Some("D:\\T"));
        // And back to a 32-bit one.
        let x64 = block(&ctx);
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().needs_nt = true;
        set_all(&mut ctx.shared.borrow_mut().env, &x64);
        assert_eq!(get(&ctx, "PROCESSOR_ARCHITECTURE").as_deref(), Some("x86"));
        assert_eq!(get(&ctx, "PROCESSOR_ARCHITEW6432").as_deref(), Some("AMD64"));
        // A Windows 95 program keeps what it was given.
        let ctx = ApiContext::default();
        set_all(&mut ctx.shared.borrow_mut().env, &["PATH=C:\\TOOLS".to_string()]);
        assert_eq!(get(&ctx, "APPDATA"), None);
        assert_eq!(get(&ctx, "PROCESSOR_ARCHITECTURE"), None);
    }

    /// #659: a program for Windows NT is told `ComSpec` as 64-bit Windows
    /// sets it up, in System32 (SysWOW64's cmd for a 32-bit one, through
    /// its redirector); a Windows 95 program keeps OTW's `SYSTEM` one. One
    /// given a Windows 95 program's block has Windows 95's replaced; one it
    /// set itself stays.
    #[test]
    fn a_programs_comspec_is_the_one_its_windows_names() {
        let kinds = [(false, false, COMSPEC_95.1), (false, true, COMSPEC_NT.1), (true, false, COMSPEC_NT.1)];
        for (x64, needs_nt, comspec) in kinds {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = x64;
            ctx.shared.borrow_mut().needs_nt = needs_nt;
            assert_eq!(get(&ctx, "ComSpec").as_deref(), Some(comspec), "64-bit {x64}, NT {needs_nt}");
            assert_eq!(get(&ctx, "COMSPEC").as_deref(), Some(comspec));
        }
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().needs_nt = true;
        assert!(block(&ctx).contains(&"ComSpec=C:\\WINDOWS\\system32\\cmd.exe".to_string()), "named as Windows names it");
        // Given a Windows 95 program's block.
        let windows_95 = block(&ApiContext::default());
        assert!(windows_95.contains(&"COMSPEC=C:\\WINDOWS\\SYSTEM\\CMD.EXE".to_string()));
        for x64 in [false, true] {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = x64;
            ctx.shared.borrow_mut().needs_nt = !x64;
            set_all(&mut ctx.shared.borrow_mut().env, &windows_95);
            assert_eq!(get(&ctx, "COMSPEC").as_deref(), Some(COMSPEC_NT.1), "64-bit {x64}");
        }
        // A command interpreter of the parent's own choosing stays.
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().needs_nt = true;
        set_all(&mut ctx.shared.borrow_mut().env, &["COMSPEC=C:\\TOOLS\\4NT.EXE".to_string()]);
        assert_eq!(get(&ctx, "ComSpec").as_deref(), Some("C:\\TOOLS\\4NT.EXE"));
    }

    /// #671: a program for Windows NT's PATH starts with
    /// `%SystemRoot%\system32`, as on 64-bit Windows (SysWOW64 through a
    /// 32-bit program's redirector), not with OTW's SYSTEM, the 64-bit
    /// System32; a Windows 95 program keeps its own. One given a Windows
    /// 95 program's block has Windows 95's default replaced, or System32
    /// put before SYSTEM; a PATH without SYSTEM stays.
    #[test]
    fn a_programs_path_starts_with_the_system_folder_its_windows_names() {
        for (x64, needs_nt, path) in [(false, false, PATH_95), (false, true, PATH_NT), (true, false, PATH_NT)] {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = x64;
            ctx.shared.borrow_mut().needs_nt = needs_nt;
            assert_eq!(get(&ctx, "PATH").as_deref(), Some(path), "64-bit {x64}, NT {needs_nt}");
        }
        assert!(PATH_NT.starts_with("C:\\WINDOWS\\system32;"));
        let windows_95 = block(&ApiContext::default());
        for x64 in [false, true] {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = x64;
            ctx.shared.borrow_mut().needs_nt = !x64;
            set_all(&mut ctx.shared.borrow_mut().env, &windows_95);
            assert_eq!(get(&ctx, "PATH").as_deref(), Some(PATH_NT), "64-bit {x64}");
        }
        assert_eq!(path_for_nt("C:\\TOOLS;C:\\WINDOWS\\SYSTEM\\;C:\\WINDOWS"), "C:\\TOOLS;C:\\WINDOWS\\system32;C:\\WINDOWS\\SYSTEM\\;C:\\WINDOWS");
        assert_eq!(path_for_nt("C:\\Windows\\System32;C:\\WINDOWS\\SYSTEM"), "C:\\Windows\\System32;C:\\WINDOWS\\SYSTEM", "has it");
        assert_eq!(path_for_nt("C:\\TOOLS"), "C:\\TOOLS");
        // A Windows 95 program given an NT block keeps it.
        let nt = { let ctx = ApiContext::default(); ctx.shared.borrow_mut().needs_nt = true; block(&ctx) };
        let ctx = ApiContext::default();
        set_all(&mut ctx.shared.borrow_mut().env, &nt);
        assert_eq!(get(&ctx, "PATH").as_deref(), Some(PATH_NT));
    }

    #[test]
    fn the_legacy_user_keeps_windows_95s_environment() {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().token = Token::legacy();
        assert_eq!(get(&ctx, "TEMP").as_deref(), Some("C:\\WINDOWS\\TEMP"));
        assert_eq!(get(&ctx, "USERPROFILE"), None);
    }
}
