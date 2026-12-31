//! What ShellExecuteA/W, ShellExecuteExA/W and FindExecutableA/W do with a
//! file, and how they fail: hInstApp (what ShellExecute returns),
//! GetLastError, and the box a failure shows. Measured on Windows
//! (`run2413.c`, testdata/run2413-windows.txt, #2413):
//!
//! - What is not there fails with 2 (SE_ERR_FNF), its folder there or not;
//!   on a drive that is not there with 5 and ERROR_INVALID_DRIVE. That
//!   comes before the verb.
//! - A verb the file's class does not have: 31 (SE_ERR_NOASSOC),
//!   ERROR_NO_ASSOCIATION, for programs and folders too.
//! - `open` (or no verb) of a file or URL that no class knows is no
//!   failure: Windows asks which program opens it, whatever
//!   SEE_MASK_FLAG_NO_UI says, and answers 42. Here the shell is asked to;
//!   with no shell there the call fails with SE_ERR_NOASSOC.
//! - ShellExecute itself shows no box for a failure. ShellExecuteEx without
//!   SEE_MASK_FLAG_NO_UI does, titled with the file, and GetLastError is
//!   ERROR_CANCELLED then, hInstApp as it is without one.
//! - A `file:` URL is the file it names, for every verb (`fileurl2435.c`,
//!   testdata/fileurl2435-windows.txt, #2435): what opens it gets its path,
//!   not the URL, without the query and an HTML page's fragment.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::assoc::{self, Opens};
use crate::win32::explorer::{self, Request};
use crate::win32::nt6::file_url::path_from_url;
use crate::win32::{crt, fileattr, sync, ApiContext, GuestMemory};

/// hInstApp of a call that did what it was asked.
const OPENED: u32 = 42;
const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_PATH_NOT_FOUND: u32 = 3;
const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_INVALID_DRIVE: u32 = 15;
const ERROR_NO_MORE_FILES: u32 = 18;
const ERROR_SHARING_VIOLATION: u32 = 32;
const ERROR_EXE_MACHINE_TYPE_MISMATCH: u32 = 216;
const ERROR_NO_ASSOCIATION: u32 = 1155;
const ERROR_CANCELLED: u32 = 1223;
/// A class whose program is not there.
const CO_E_APPNOTFOUND: u32 = 0x8004_01F5;

/// A failure: hInstApp and the last error.
type Failure = (u32, u32);
const NOT_THERE: Failure = (2, ERROR_FILE_NOT_FOUND);
const NO_ASSOCIATION: Failure = (31, ERROR_NO_ASSOCIATION);
const PROGRAM_GONE: Failure = (5, CO_E_APPNOTFOUND);

/// One ShellExecute call: its texts as guest paths are kept (UTF-8).
#[derive(Default)]
pub struct Call {
    pub verb: Vec<u8>,
    /// None: lpFile is NULL.
    pub file: Option<Vec<u8>>,
    pub parameters: Vec<u8>,
    pub directory: Vec<u8>,
    pub show: u32,
    /// The window a box is shown over.
    pub owner: u32,
    /// Whether a failure is told in a box (ShellExecuteEx without
    /// SEE_MASK_FLAG_NO_UI).
    pub tells: bool,
}

/// What a call answers: hInstApp, and the handle of the process it started
/// (0: none).
pub struct Answer {
    pub value: u32,
    pub process: u32,
}

/// Do `call`; its failure is in the last error.
pub fn execute(ctx: &ApiContext, memory: &mut dyn GuestMemory, call: &Call) -> Answer {
    let before = ctx.shared.borrow().last_error;
    match open(ctx, memory, call) {
        Ok(process) => {
            // (Looking is no failure of the caller's.)
            ctx.shared.borrow_mut().last_error = before;
            Answer { value: OPENED, process }
        }
        Err(failure) => {
            let (error, text) = told(call, failure);
            if let Some(text) = text {
                let units = |text: &str| text.encode_utf16().collect::<Vec<u16>>();
                // MB_ICONERROR
                crate::win32::dlls::registry::message_box_wide(ctx, memory, call.owner, &units(&text), &units(&title(ctx, call)), 0x10, true);
            }
            ctx.shared.borrow_mut().last_error = error;
            Answer { value: failure.0, process: 0 }
        }
    }
}

/// The last error `failure` leaves, and the text of its box when it shows
/// one (none when the user just said no to elevating the program).
fn told(call: &Call, failure: Failure) -> (u32, Option<String>) {
    if !call.tells || failure.1 == ERROR_CANCELLED {
        return (failure.1, None);
    }
    let text = match failure.1 {
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => "This file or folder is not there. Check its name and try again.",
        ERROR_INVALID_DRIVE => "This file's drive is not there.",
        ERROR_ACCESS_DENIED => "You are not allowed to open this file.",
        ERROR_SHARING_VIOLATION => "Another program is using this file.",
        ERROR_EXE_MACHINE_TYPE_MISMATCH => "This file is not a program that runs on this computer.",
        ERROR_NO_ASSOCIATION => "No program is set up to do this with this file. Choose one in Settings, Default apps.",
        CO_E_APPNOTFOUND => "The program that opens this file is not there. Choose another in Settings, Default apps.",
        _ => "This file could not be opened.",
    };
    (ERROR_CANCELLED, Some(text.to_string()))
}

/// A failure's box is titled with the file as the caller named it; with
/// none named, the folder the call was for.
fn title(ctx: &ApiContext, call: &Call) -> String {
    let file = String::from_utf8_lossy(call.file.as_deref().unwrap_or_default()).trim_matches('"').to_string();
    if file.is_empty() {
        return String::from_utf8_lossy(&folder_of(ctx, &call.directory)).into_owned();
    }
    file
}

/// lpDirectory in full, or the current folder.
fn folder_of(ctx: &ApiContext, directory: &[u8]) -> Vec<u8> {
    if directory.is_empty() { ctx.shared.borrow().current_dir.clone() } else { crt::absolute(ctx, directory) }
}

/// Whether `verb` is the one a double click means.
fn opens(verb: &str) -> bool {
    verb.is_empty() || verb == "open"
}

/// Open what `call` names: the process started (0: none).
fn open(ctx: &ApiContext, memory: &mut dyn GuestMemory, call: &Call) -> Result<u32, Failure> {
    let verb = String::from_utf8_lossy(&call.verb).to_ascii_lowercase();
    let given = String::from_utf8_lossy(call.file.as_deref().unwrap_or_default());
    if given.is_empty() {
        return open_folder_of(ctx, call);
    }
    if given.chars().all(|c| c == '"') {
        return open_this_pc(&verb);
    }
    let file = assoc::spelled(&given).filter(|file| !file.is_empty()).ok_or(NOT_THERE)?;
    // A `file:` URL: the file, folder or program it names (#2435).
    let by_url = is_file_url(&file);
    let file = if by_url { named_by_url(ctx, &file)? } else { file };
    if file.is_empty() {
        return open_this_pc(&verb);
    }
    // A shortcut: its target, with its arguments, folder, show command
    // (#1820, #1829) and path (#1845).
    let (file, parameters, directory, show, link) = crate::win32::lnk::for_shell_execute(ctx, file.into_bytes(), call.parameters.clone(), call.directory.clone(), call.show);
    // A folder opens in the shell's folder window (#122), an
    // `ms-settings:` link in Settings.
    if explorer::shell_execute(ctx, verb.as_bytes(), &file, &directory) {
        return Ok(0);
    }
    let text = String::from_utf8_lossy(&file).into_owned();
    let mut start = |verb: &str, program: &[u8], parameters: &[u8]| {
        sync::shell_start(ctx, memory, verb.as_bytes(), program, parameters, &directory, show, link.clone()).map_err(start_failure)
    };
    let hkcu = ctx.shared.borrow().token.hkcu().join("\\");
    if let Some(scheme) = assoc::url_scheme(&text) {
        return match assoc::url_opens(scheme, &verb, &hkcu) {
            Opens::With(command) => {
                let (program, template) = assoc::split_command(&command);
                if !program_there(ctx, &program) {
                    // (Windows: with a verb the class counts as none.)
                    return Err(if verb.is_empty() { PROGRAM_GONE } else { NO_ASSOCIATION });
                }
                let parameters = assoc::arguments(&template, &text, &String::from_utf8_lossy(&parameters));
                start(&verb, program.as_bytes(), parameters.as_bytes())
            }
            // Registered programs could open it: the shell asks which (#593).
            _ if explorer::offer_url_choice(ctx, verb.as_bytes(), &file) => Ok(0),
            Opens::Unknown if opens(&verb) => ask_for_a_program(&text),
            _ => Err(NO_ASSOCIATION),
        };
    }
    let Some(path) = located(ctx, &text, &directory) else {
        // Explorer, Task Manager: the shell's own (#2400).
        if explorer::open_shell_program(ctx, verb.as_bytes(), &file, &directory, &file, &parameters) {
            return Ok(0);
        }
        // (A program by its path: the start's own lookup has the last word.)
        if sync::is_program(&file) && text.contains(['\\', '/', ':']) && (opens(&verb) || verb == "runas") {
            return start(&verb, &file, &parameters).map_err(|failure| if failure == NOT_THERE { missing(ctx, &text, &directory) } else { failure });
        }
        return Err(missing(ctx, &text, &directory));
    };
    if sync::is_program(path.as_bytes()) {
        return if opens(&verb) || verb == "runas" { start(&verb, path.as_bytes(), &parameters) } else { Err(NO_ASSOCIATION) };
    }
    if is_there(ctx, path.as_bytes()) == Some(true) {
        return Err(NO_ASSOCIATION); // a folder, and no verb of folders'
    }
    let by = assoc::document_opens(&path, &verb, &hkcu);
    let (program, arguments) = match by {
        Opens::With(_) => assoc::for_shell_execute(ctx, verb.as_bytes(), path.as_bytes(), &parameters, b""),
        _ => (path.clone().into_bytes(), Vec::new()),
    };
    // A picture no program that is there opens: the shell's picture viewer
    // (#1031).
    if explorer::open_picture(ctx, verb.as_bytes(), path.as_bytes(), b"", &program) {
        return Ok(0);
    }
    match by {
        // (Windows: with a verb the class of what a URL names counts as none.)
        Opens::With(_) => start(&verb, &program, &arguments).map_err(|failure| match failure {
            NOT_THERE if by_url && !verb.is_empty() => NO_ASSOCIATION,
            NOT_THERE => PROGRAM_GONE,
            failure => failure,
        }),
        Opens::Unknown if opens(&verb) => ask_for_a_program(&path),
        _ => Err(NO_ASSOCIATION),
    }
}

/// The full path a `file:` URL names, as the drive spells it; empty for a
/// URL without a path (`file:///`: This PC). The shell takes the path name
/// by name (measured, #2435): one that is not in full, or has `.`, `..`, an
/// empty name or a `/` left in it (from a `%2F`) is not there, whatever
/// the file system would make of it. So is one on a missing drive.
fn named_by_url(ctx: &ApiContext, url: &str) -> Result<String, Failure> {
    let path = path_for_shell(url).ok_or(NOT_THERE)?;
    if path.is_empty() {
        return Ok(path);
    }
    if !drive_there(path.as_bytes()) {
        return Err(NOT_THERE);
    }
    if path.ends_with('\\') {
        return Ok(path); // a drive's root
    }
    if is_there(ctx, path.as_bytes()).is_none() {
        return Err(NOT_THERE);
    }
    let real = fileattr::convert_guest(ctx, path.as_bytes(), fileattr::Form::Long).unwrap_or_else(|_| path.clone());
    Ok(if path.starts_with('\\') { real } else { format!("{}{}", real[..1].to_ascii_uppercase(), &real[1..]) })
}

/// Whether `text` is a `file:` URL, which the shell opens as the path it
/// names.
pub fn is_file_url(text: &str) -> bool {
    assoc::url_scheme(text).is_some_and(|scheme| scheme.eq_ignore_ascii_case("file"))
}

/// The part of [`named_by_url`] that is about the text alone (OTW's own
/// Run dialog and `explorer URL` look on the drive themselves, #2457): the
/// path, a drive's root with its separator (`C:\`), empty for This PC;
/// None for a URL whose path the shell does not take.
pub fn path_for_shell(url: &str) -> Option<String> {
    let path = String::from_utf16_lossy(&path_from_url(&url.encode_utf16().collect::<Vec<u16>>())?);
    // (One separator at the end does not count, after a file's name too.)
    let path = path.strip_suffix('\\').unwrap_or(&path);
    if path.is_empty() {
        return Some(String::new());
    }
    let drive = path.as_bytes().get(1) == Some(&b':') && path.as_bytes()[0].is_ascii_alphabetic();
    if drive && path.len() == 2 {
        return Some(format!("{}\\", path.to_ascii_uppercase()));
    }
    let names = if drive { path[2..].strip_prefix('\\') } else { path.strip_prefix("\\\\") }?;
    if path.contains('/') || names.split('\\').any(|name| matches!(name, "" | "." | "..")) {
        return None;
    }
    // (Nor do the dots and spaces the file system drops.)
    Some(path.trim_end_matches(['.', ' ']).to_string())
}

/// This PC, which a name of just quotes and a `file:` URL without a path
/// open: OTW's folder window shows the drives in the root of drive C:.
fn open_this_pc(verb: &str) -> Result<u32, Failure> {
    if !explorer::opens_folder(verb.as_bytes()) {
        return Err(NO_ASSOCIATION);
    }
    explorer::ask(Request::Folder { path: "C:\\".to_string(), select: Vec::new() });
    Ok(0)
}

/// With no file: the folder lpDirectory names (the root of its drive when
/// it is not there) opens, else the user's documents for a NULL file and
/// the current folder for an empty one.
fn open_folder_of(ctx: &ApiContext, call: &Call) -> Result<u32, Failure> {
    if !explorer::opens_folder(&call.verb) {
        return Err(NO_ASSOCIATION);
    }
    let documents = if call.file.is_none() && call.directory.is_empty() { crate::win32::unicode::special_folder(ctx, 5) } else { None };
    if let Some(path) = &documents {
        // (Made when it is first asked for, as SHGetFolderPath makes it.)
        let _ = crt::resolve(ctx, path.as_bytes(), crate::win32::security::FileOp::Write).map(std::fs::create_dir_all);
    }
    let folder = documents.map_or_else(|| folder_of(ctx, &call.directory), String::into_bytes);
    let folder = if is_there(ctx, &folder) == Some(true) { folder } else { [folder.get(..2).unwrap_or(b"C:"), b"\\"].concat() };
    explorer::ask(Request::Folder { path: String::from_utf8_lossy(&folder).into_owned(), select: Vec::new() });
    Ok(0)
}

/// The shell is asked to open `file`, a document or URL no class knows: it
/// shows its Open with picker (#2441), as Windows does, and the program
/// the user chooses there opens it. Without a shell nobody is asked, so
/// the call fails.
fn ask_for_a_program(file: &str) -> Result<u32, Failure> {
    if explorer::ask(Request::OpenWith { file: file.to_string(), exec: true }) { Ok(0) } else { Err(NO_ASSOCIATION) }
}

/// The failure of a start that failed with `code`.
fn start_failure(code: u32) -> Failure {
    match code {
        // (Not CreateProcess's ERROR_BAD_EXE_FORMAT, nor SE_ERR_BADFORMAT.)
        193 | ERROR_EXE_MACHINE_TYPE_MISMATCH => (5, ERROR_EXE_MACHINE_TYPE_MISMATCH),
        code => crate::win32::security::elevation::shell_execute_result(Err(code)),
    }
}

/// Whether `path` (in full) is there: `Some(true)` a folder, `Some(false)`
/// a file, as the caller's file system redirector shows it.
fn is_there(ctx: &ApiContext, path: &[u8]) -> Option<bool> {
    let paths = crt::Paths::of(ctx);
    let look = |path: &[u8]| paths.resolve(path, crate::win32::security::FileOp::Read).ok().filter(|host| host.exists()).map(|host| host.is_dir());
    look(path).or_else(|| crt::system32_in_system(&paths.absolute(path)).and_then(|system| look(&system)))
}

/// Whether a class's program can be started: one named in full has to be
/// there, a bare name is looked for when it starts.
fn program_there(ctx: &ApiContext, program: &str) -> bool {
    !program.contains('\\') || is_there(ctx, program.as_bytes()) == Some(false)
}

/// The full path of `file` (no URL): a bare name where programs are looked
/// for (`assoc::shell_execute_search`), anything else, or a bare name not
/// found there, in lpDirectory or the current folder. None: not there.
fn located(ctx: &ApiContext, file: &str, directory: &[u8]) -> Option<String> {
    let hkcu = ctx.shared.borrow().token.hkcu().join("\\");
    if let Some(found) = assoc::shell_execute_search(ctx, file, &hkcu, directory) {
        return Some(found.program);
    }
    let path = explorer::full_path(ctx, file.as_bytes(), directory);
    is_there(ctx, &path).map(|_| String::from_utf8_lossy(&path).into_owned())
}

/// Why `file`, which was not found, does not open.
fn missing(ctx: &ApiContext, file: &str, directory: &[u8]) -> Failure {
    let path = explorer::full_path(ctx, file.as_bytes(), directory);
    if !drive_there(&path) {
        return (5, ERROR_INVALID_DRIVE);
    }
    match crt::Paths::of(ctx).resolve(&path, crate::win32::security::FileOp::Read) {
        Err(ERROR_ACCESS_DENIED) => (5, ERROR_ACCESS_DENIED),
        _ => NOT_THERE,
    }
}

/// Whether the drive of `path` (in full) is there.
fn drive_there(path: &[u8]) -> bool {
    match path {
        [letter, b':', ..] if letter.is_ascii_alphabetic() => crt::drive_letters() & 1 << (letter.to_ascii_uppercase() - b'A') != 0,
        _ => true,
    }
}

/// FindExecutable: the program that opens `file` (a program is its own),
/// or the value returned and the last error.
pub fn find_executable(ctx: &ApiContext, file: &str, directory: &[u8]) -> Result<String, Failure> {
    let file = assoc::spelled(file).ok_or(NOT_THERE)?;
    if file.is_empty() {
        return Err((31, ERROR_NO_MORE_FILES));
    }
    if assoc::url_scheme(&file).is_some() {
        return Err(NOT_THERE); // files only, whatever opens its scheme
    }
    let Some(path) = located(ctx, &file, directory) else {
        let path = explorer::full_path(ctx, file.as_bytes(), directory);
        let folder = path.iter().rposition(|&b| b == b'\\').map(|at| &path[..=at]);
        let named = file.contains(['\\', '/', ':']);
        return Err(if named && folder.is_some_and(|folder| is_there(ctx, folder) != Some(true)) { (2, ERROR_PATH_NOT_FOUND) } else { NOT_THERE });
    };
    if is_there(ctx, path.as_bytes()) == Some(true) || assoc::extension(&path).is_none() {
        return Err((31, ERROR_NO_MORE_FILES));
    }
    if sync::is_program(path.as_bytes()) || assoc::is_batch(&path) {
        return Ok(path);
    }
    let hkcu = ctx.shared.borrow().token.hkcu().join("\\");
    let Opens::With(command) = assoc::document_opens(&path, "", &hkcu) else { return Err((31, 0)) };
    let program = assoc::split_command(&command).0;
    located(ctx, &program, b"").ok_or((31, ERROR_FILE_NOT_FOUND))
}

/// FindExecutable's call: the value it returns; the program's path (empty
/// after a failure) goes to `out`, which holds MAX_PATH characters.
pub fn find_executable_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, (file, directory, out): (u64, u64, u64), wide: bool) -> u32 {
    use crate::win32::unicode;
    let read = |memory: &mut dyn GuestMemory, va: u64| match (va, wide) {
        (0, _) => Vec::new(),
        (_, true) => crt::wide_path(&unicode::read_wstr_at(memory, va)),
        (_, false) => {
            let text = crate::win32::read_cstr_at(memory, va);
            crt::path_in(ctx, memory, text)
        }
    };
    let (file, directory) = (read(memory, file), read(memory, directory));
    let before = ctx.shared.borrow().last_error;
    let (value, error, program) = match find_executable(ctx, &String::from_utf8_lossy(&file), &directory) {
        Ok(program) => (OPENED, before, program),
        Err((value, error)) => (value, error, String::new()),
    };
    if out != 0 {
        if wide {
            let units: Vec<u16> = program.encode_utf16().take(259).collect();
            unicode::write_wide_at(memory, out, &units, true);
        } else {
            let mut bytes = unicode::string_to_ansi(&program);
            bytes.truncate(259);
            bytes.push(0);
            let _ = memory.write_bytes_at(out, &bytes);
        }
    }
    ctx.shared.borrow_mut().last_error = error;
    value
}

#[cfg(test)]
#[path = "shellexec_run2413_tests.rs"]
mod run2413_tests;
#[cfg(test)]
#[path = "shellexec_file_url_tests.rs"]
mod file_url_tests;
