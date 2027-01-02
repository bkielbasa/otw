//! Starting programs: CreateProcess's options, STARTUPINFO, ShellExecute and the program found.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::GuestMemoryAt;

/// What `CreateProcess` asks for besides the program: the environment,
/// the handles to inherit (`PROC_THREAD_ATTRIBUTE_HANDLE_LIST` in an
/// extended STARTUPINFO), whether to start suspended.
pub fn launch_options(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], wide: bool) -> crate::win32::LaunchOptions {
    let flags = args[5];
    // (The environment block and STARTUPINFO whole: Chromium's are in its
    // heap above 4 GiB, #1983.)
    let (block, info) = (crate::win32::x64::whole_arg(ctx, args, 6), crate::win32::x64::whole_arg(ctx, args, 8));
    let environment = (block != 0).then(|| {
        let unicode = flags & 0x400 != 0;
        let mut strings = Vec::new();
        let mut at = block;
        loop {
            let text = if unicode {
                let units = crate::win32::unicode::read_wstr_at(memory, at);
                at += 2 * (units.len() as u64 + 1);
                String::from_utf16_lossy(&units)
            } else {
                // (Whole: PATH may be over 4096 bytes, and the next string
                // starts at this one's end, #2963.)
                let bytes = crate::kernel::memory::read_long_cstr_at(memory, at);
                at += bytes.len() as u64 + 1;
                // (In the code page for the program's call, #726.)
                String::from_utf8_lossy(&crate::win32::crt::path_in(ctx, memory, bytes)).into_owned()
            };
            if text.is_empty() || strings.len() > 4096 {
                break;
            }
            strings.push(text);
        }
        strings
    });
    let mut handles = None;
    let mut pseudo_console = None;
    let mut sandbox = crate::win32::sandbox::Launch::default();
    if flags & 0x8_0000 != 0 && info != 0 {
        // STARTUPINFOEX: the attribute list follows STARTUPINFO.
        let x64 = memory.ptr_size() == 8;
        let list = memory.read_ptr_at(info + if x64 { 104 } else { 68 }).unwrap_or(0);
        if list != 0 && memory.read_u32_at(list) == Some(0x4C57_544F) {
            let entries = memory.read_u32_at(list + 4).unwrap_or(0).min(16);
            for index in 0..entries {
                let entry = list + 8 + u64::from(index) * 24;
                let attribute = memory.read_u64_at(entry).unwrap_or(0);
                let value = memory.read_u64_at(entry + 8).unwrap_or(0);
                let size = memory.read_u64_at(entry + 16).unwrap_or(0) as u32;
                if attribute == 0x2_0002 {
                    let width = memory.ptr_size();
                    let list: Vec<u32> = (0..size / width).filter_map(|i| memory.read_ptr_at(value + u64::from(i * width)).map(|h| h as u32)).collect();
                    handles = Some(list);
                }
                // PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE: the value is the
                // HPCON itself, not where it is (#2230).
                if attribute == 0x2_0016 && value != 0 {
                    // (Or a program's own record of one a host program
                    // of its own serves, #2307.)
                    pseudo_console = Some(crate::win32::dlls::registry::console().condrv_hpcon(ctx, memory, value).unwrap_or(value));
                }
                // Jobs, mitigations, child process policy, the AppContainer.
                crate::win32::sandbox::attribute(memory, attribute, value, size, &mut sandbox);
            }
        }
    }
    // STARTUPINFO's lpDesktop: the desktop it is to be on.
    if info != 0 {
        let at = memory.read_ptr_at(info + u64::from(memory.ptr_size()) * 2).unwrap_or(0);
        if at != 0 {
            let name = if wide {
                String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(memory, at))
            } else {
                String::from_utf8_lossy(&crate::win32::read_cstr_at(memory, at)).into_owned()
            };
            sandbox.desktop = (!name.is_empty()).then_some(name);
        }
    }
    // Without one of its own, a child gets the parent's environment as it
    // now is.
    let environment = environment.or_else(|| Some(crate::win32::env::block(ctx)));
    let std_handles = (info != 0).then(|| startup_std_handles(memory, info)).flatten();
    crate::win32::LaunchOptions {
        environment,
        handles,
        inherit: args[4] != 0,
        suspended: flags & 4 != 0,
        detached: false,
        standalone: false,
        std_handles,
        creation_flags: flags,
        hidden: startup_show(memory, info) == Some(0),
        show: startup_show(memory, info),
        // (A shortcut's path as the title, handed on, #1845.)
        link: if startup_flags(memory, info) & STARTF_TITLEISLINKNAME != 0 { startup_title(memory, info, wide) } else { None },
        title: if info != 0 { startup_title(memory, info, wide) } else { None },
        sandbox,
        image64: None,
        service: false,
        crt_block: startup_crt_block(memory, info),
        pseudo_console,
    }
}

/// STARTUPINFO's cbReserved2 bytes at lpReserved2 (the C runtime's
/// descriptors, `ucrt::inherit`, #2145): None for none.
pub(super) fn startup_crt_block(memory: &mut dyn GuestMemory, info: u64) -> Option<Vec<u8>> {
    if info == 0 {
        return None;
    }
    let (size_at, block_at) = if memory.ptr_size() == 8 { (66, 72) } else { (50, 52) };
    let size = memory.read_bytes_at(info + size_at, 2).map(|b| u16::from_le_bytes([b[0], b[1]]))?;
    let block = memory.read_ptr_at(info + block_at)?;
    if size == 0 || block == 0 {
        return None;
    }
    memory.read_bytes_at(block, usize::from(size))
}

/// Whether a C runtime's start-up ends the program for the block it is
/// given (`crt2874.c`, #2874: the UCRT, in the program or as its DLL,
/// x86 and x64): a count of 8192 or more, or a negative one, whatever the
/// block's size; smaller counts beyond the block do not. None for a block
/// shorter than its count's four bytes: it is read past its end, and ends
/// the program or not by what follows it.
pub(crate) fn crt_block_ends_start_up(block: &[u8]) -> Option<bool> {
    block.first_chunk::<4>().map(|count| !(0..8192).contains(&i32::from_le_bytes(*count)))
}

/// What the process was started with, in a line: said when its C runtime
/// ends it for an invalid parameter (0xC0000417), which a block of
/// lpReserved2 with a count that cannot be does at start-up, right after
/// GetStartupInfoW (#2874).
pub(crate) fn startup_note(ctx: &ApiContext) -> String {
    let shared = ctx.shared.borrow();
    let block = match &shared.startup_crt_block {
        None => String::from("no lpReserved2 block"),
        Some(bytes) => {
            let first: String = bytes.iter().take(16).map(|byte| format!("{byte:02x}")).collect();
            let count = bytes.first_chunk::<4>().map_or(String::from("none"), |count| i32::from_le_bytes(*count).to_string());
            let verdict = match crt_block_ends_start_up(bytes) {
                Some(true) => ", which ends a C runtime's start-up",
                Some(false) => "",
                None => ", read past its end",
            };
            format!("an lpReserved2 block of {} bytes, count {count}{verdict}, first bytes {first}", bytes.len())
        }
    };
    format!(
        "[crt] process {:#x} ({}-bit) was started with {block}; standard handles {:x?}, none {:?}, from STARTUPINFO {}; show {:?}",
        shared.pid,
        if shared.x64 { 64 } else { 32 },
        shared.std_handles,
        shared.std_none,
        shared.std_given,
        shared.startup_show
    )
}

/// STARTUPINFO's lpTitle: the title of the console window a program in a
/// console of its own gets (`start "title" program`).
pub(super) fn startup_title(memory: &mut dyn GuestMemory, info: u64, wide: bool) -> Option<String> {
    let at = memory.read_ptr_at(info + u64::from(memory.ptr_size()) * 3).unwrap_or(0);
    if at == 0 {
        return None;
    }
    let text = if wide {
        String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(memory, at))
    } else {
        String::from_utf8_lossy(&crate::win32::read_cstr_at(memory, at)).into_owned()
    };
    (!text.is_empty()).then_some(text)
}

/// The show command a STARTUPINFO at `info` gives the program
/// (`STARTF_USESHOWWINDOW`'s `wShowWindow`; `SW_HIDE` hides it).
pub(super) fn startup_show(memory: &mut dyn GuestMemory, info: u64) -> Option<u16> {
    if info == 0 {
        return None;
    }
    let x64 = memory.ptr_size() == 8;
    let flags = startup_flags(memory, info);
    let show = memory.read_bytes_at(info + if x64 { 64 } else { 48 }, 2).map_or(1, |b| u16::from_le_bytes([b[0], b[1]]));
    (flags & STARTF_USESHOWWINDOW != 0).then_some(show)
}

/// A STARTUPINFO's dwFlags (0: none given).
fn startup_flags(memory: &mut dyn GuestMemory, info: u64) -> u32 {
    if info == 0 {
        return 0;
    }
    memory.read_u32_at(info + if memory.ptr_size() == 8 { 60 } else { 44 }).unwrap_or(0)
}

/// STARTUPINFO's dwFlags: `wShowWindow` counts.
pub const STARTF_USESHOWWINDOW: u32 = 0x1;

/// STARTUPINFO's dwFlags: `hStdInput`, `hStdOutput` and `hStdError` count.
pub const STARTF_USESTDHANDLES: u32 = 0x100;

/// STARTUPINFO's dwFlags: lpTitle is the path of the shortcut (.lnk) the
/// program was started from.
pub const STARTF_TITLEISLINKNAME: u32 = 0x800;

/// GetStartupInfoA (`wide` false) or W: the process's STARTUPINFO at `at`,
/// its size in `cb`; the show command it was started with
/// (`STARTF_USESHOWWINDOW`, #1829), the standard handles its parent's
/// STARTUPINFO gave it (`STARTF_USESTDHANDLES`, `crt2874.c`, #2906) and,
/// started from a shortcut, the shortcut's path as lpTitle
/// (`STARTF_TITLEISLINKNAME`, as Windows' shell sets them: measured,
/// notes/pic1015-1820.md; #1845), the rest zero. `at` is whole (#2084).
pub fn write_startup_info(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u64, wide: bool) {
    // (The fields after cb: lpTitle is the 3rd, dwFlags the 11th,
    // wShowWindow the 12th, cbReserved2 and lpReserved2 the 13th and 14th,
    // hStdInput, hStdOutput and hStdError the 15th to 17th.)
    let mut values = [0u32; 17];
    if let Some(show) = ctx.shared.borrow().startup_show {
        values[10] = STARTF_USESHOWWINDOW;
        values[11] = u32::from(show);
    }
    if let Some(title) = link_title(ctx, memory, wide) {
        values[2] = title;
        values[10] |= STARTF_TITLEISLINKNAME;
    }
    // The C runtime's descriptors its parent gave it (#2145): a C runtime
    // linked into the program reads them from here.
    if let Some((size, va)) = crt_block(ctx, memory) {
        values[12] = size;
        values[13] = va;
    }
    if ctx.shared.borrow().std_given {
        values[10] |= STARTF_USESTDHANDLES;
        for (slot, which) in values[14..17].iter_mut().zip([-10i32, -11, -12]) {
            *slot = crate::win32::kernel32_base::std_handle(ctx, which as u32);
        }
    }
    crate::win32::x64::write_struct_at(memory, &crate::win32::x64::STARTUPINFO, at, &values);
}

/// The path of the shortcut the process was started from, as text (ANSI
/// or UTF-16, ended by a NUL) in its memory: made once, kept for the
/// process as Windows keeps STARTUPINFO's strings.
fn link_title(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool) -> Option<u32> {
    let link = ctx.shared.borrow().startup_link.clone()?;
    let kept = ctx.shared.borrow().startup_link_va[usize::from(wide)];
    if kept != 0 {
        return Some(kept);
    }
    let bytes: Vec<u8> = if wide {
        link.encode_utf16().chain(Some(0)).flat_map(u16::to_le_bytes).collect()
    } else {
        let mut bytes = crate::win32::unicode::string_to_ansi(&link);
        bytes.push(0);
        bytes
    };
    let va = crate::win32::vmem::heap_alloc(ctx, memory, bytes.len() as u32)?;
    memory.write_bytes(va, &bytes)?;
    ctx.shared.borrow_mut().startup_link_va[usize::from(wide)] = va;
    Some(va)
}

/// The lpReserved2 bytes the process was started with, in its memory
/// (made once and kept, as STARTUPINFO's are): their size and address.
fn crt_block(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Option<(u32, u32)> {
    let block = ctx.shared.borrow().startup_crt_block.clone()?;
    let size = block.len().min(usize::from(u16::MAX));
    let kept = ctx.shared.borrow().startup_crt_block_va;
    if kept != 0 {
        return Some((size as u32, kept));
    }
    let va = crate::win32::vmem::heap_alloc(ctx, memory, size as u32)?;
    memory.write_bytes(va, &block[..size])?;
    ctx.shared.borrow_mut().startup_crt_block_va = va;
    Some((size as u32, va))
}

/// The standard handles a STARTUPINFO at `info` gives the program
/// (`STARTF_USESTDHANDLES`): input, output, error.
pub(super) fn startup_std_handles(memory: &mut dyn GuestMemory, info: u64) -> Option<[u32; 3]> {
    let x64 = memory.ptr_size() == 8;
    let flags = memory.read_u32_at(info + if x64 { 60 } else { 44 })?;
    if flags & STARTF_USESTDHANDLES == 0 {
        return None;
    }
    let (first, width) = if x64 { (80, 8) } else { (56, 4) };
    let mut handles = [0; 3];
    for (index, handle) in handles.iter_mut().enumerate() {
        *handle = memory.read_ptr_at(info + first + width * index as u64)? as u32;
    }
    Some(handles)
}

/// Whether ShellExecute starts `file` as a program (rather than opening
/// it with one).
/// `explorer.exe "C:\...\program.exe"`: installers start what they
/// installed through Explorer (so that it does not inherit their rights).
/// Explorer opens the program: its command line, quoted.
pub(super) fn through_explorer(application: &[u8], command_line: &[u8]) -> Option<Vec<u8>> {
    let text = String::from_utf8_lossy(command_line);
    let text = text.trim_start();
    let (first, rest) = match text.strip_prefix('"') {
        Some(quoted) => quoted.split_once('"').unwrap_or((quoted, "")),
        None => text.split_once(' ').unwrap_or((text, "")),
    };
    let first = if application.is_empty() { first.to_string() } else { String::from_utf8_lossy(application).into_owned() };
    let base = first.rsplit(['\\', '/']).next().unwrap_or(&first).to_ascii_lowercase();
    if base != "explorer.exe" && base != "explorer" {
        return None;
    }
    let target = rest.trim().trim_matches('"');
    (is_program(target.as_bytes()) && !target.contains('"')).then(|| format!("\"{target}\"").into_bytes())
}

pub(crate) fn is_program(file: &[u8]) -> bool {
    let text = String::from_utf8_lossy(file).trim().trim_matches('"').to_ascii_lowercase();
    text.ends_with(".exe") || text.ends_with(".com") || text.ends_with(".msi")
}

/// The program at guest path `path`, as User Account Control sees it.
fn elevation_program(path: &[u8]) -> Option<crate::win32::security::elevation::Program> {
    let host = crate::win32::crt::host_path(path)?;
    crate::win32::security::elevation::Program::read(&String::from_utf8_lossy(path), &host)
}

/// Start the program `file` with `parameters` as ShellExecute does with
/// `verb`: asking the user first when the program needs elevation or the
/// verb is "runas". It gets `show` (nShow, or its shortcut's) in its
/// STARTUPINFO (#1829), and `link`, the shortcut it was started from,
/// there as lpTitle with STARTF_TITLEISLINKNAME (#1845). The new process's
/// handle, or the error (file not found, `ERROR_CANCELLED` when the user
/// said no).
#[allow(clippy::too_many_arguments)]
pub(crate) fn shell_start(ctx: &ApiContext, memory: &mut dyn GuestMemory, verb: &[u8], file: &[u8], parameters: &[u8], directory: &[u8], show: u32, link: Option<String>) -> Result<u32, u32> {
    use crate::win32::security::elevation;
    let launcher = ctx.shared.borrow().launcher.0.clone().ok_or(2u32)?;
    let file = String::from_utf8_lossy(file).trim().trim_matches('"').as_bytes().to_vec();
    // A Windows Installer package opens with msiexec.
    if file.to_ascii_lowercase().ends_with(b".msi") {
        let package = crate::win32::crt::absolute(ctx, &file);
        let mut arguments = [b"/i \"".as_slice(), &package, b"\""].concat();
        if !parameters.is_empty() {
            arguments.push(b' ');
            arguments.extend_from_slice(parameters);
        }
        return shell_start(ctx, memory, b"open", b"C:\\WINDOWS\\SYSTEM\\msiexec.exe", &arguments, directory, show, link);
    }
    let path = first_program(shell_candidates(ctx, &file)).ok_or(2u32)?;
    let token = ctx.shared.borrow().token.clone();
    let runas = elevation::verb_elevates(&String::from_utf8_lossy(verb));
    let program = elevation_program(&path);
    let needed = program.as_ref().is_some_and(|program| elevation::needs_elevation(program, &token));
    let elevated = if (runas || needed) && !token.elevated && !token.is_legacy() {
        let program = program.unwrap_or_default();
        let pid = ctx.shared.borrow().pid;
        let text = String::from_utf8_lossy(&path).into_owned();
        let answer = elevation::ask(&token, &text, &program, || {
            memory.pump(true);
            !memory.stopping() && !crate::win32::kobj::with(|k| k.processes.get(&pid).is_some_and(|p| p.terminated))
        });
        match answer {
            Ok(token) => {
                eprintln!("[uac] {text} runs elevated as {}", token.user.name);
                Some(token)
            }
            Err(code) => {
                eprintln!("[uac] {text}: elevation declined");
                return Err(code);
            }
        }
    } else {
        None
    };
    let mut command_line = [b"\"".as_slice(), &path, b"\""].concat();
    if !parameters.is_empty() {
        command_line.push(b' ');
        command_line.extend_from_slice(parameters);
    }
    let directory = if directory.is_empty() {
        ctx.shared.borrow().current_dir.clone()
    } else {
        crate::win32::crt::absolute(ctx, directory)
    };
    let options = crate::win32::LaunchOptions {
        // With the folders its App Paths key names first on PATH (#581).
        environment: Some(crate::win32::env::block_for_program(ctx, &String::from_utf8_lossy(&path))),
        handles: None,
        inherit: false,
        suspended: false,
        detached: false,
        // A program in its own right: an elevated copy talks to the one
        // that asked for it (installers' UAC plug-ins), an installer's
        // Finish starts the installed program.
        standalone: true,
        std_handles: None,
        show: Some(show as u16),
        hidden: show == 0,
        link,
        ..Default::default()
    };
    // The child gets the elevated token instead of this process's.
    ctx.shared.borrow_mut().pending_token = elevated;
    if let Err(code) = crate::win32::sandbox::launching(ctx, &options.sandbox, 0) {
        ctx.shared.borrow_mut().pending_token = None;
        return Err(code);
    }
    let started = launcher.start(ctx, &path, &command_line, &directory, options);
    crate::win32::sandbox::launched(ctx);
    ctx.shared.borrow_mut().pending_token = None;
    match started {
        Ok(pid) => {
            let process = create(ctx, None, Object::Process { pid, exit: None, thread: None });
            refresh_processes(ctx);
            Ok(process)
        }
        Err(error) => {
            let code = start_error_code(&error);
            eprintln!("[shell] {} did not start (error {code}): {error}", String::from_utf8_lossy(&path));
            Err(code)
        }
    }
}

/// The Win32 error for a launcher's failure to start a program (from its
/// message): a file that is not there is ERROR_FILE_NOT_FOUND, one that
/// cannot be read ERROR_ACCESS_DENIED, memory ERROR_NOT_ENOUGH_MEMORY,
/// anything else a file it cannot load as a program, ERROR_BAD_EXE_FORMAT.
/// ShellExecute used to answer "file not found" for all of them (#94).
pub(crate) fn start_error_code(message: &str) -> u32 {
    let text = message.to_ascii_lowercase();
    if ["not found", "no such file", "not on a drive", "cannot find"].iter().any(|t| text.contains(t)) {
        2 // ERROR_FILE_NOT_FOUND
    } else if text.contains("denied") || text.contains("permission") {
        5 // ERROR_ACCESS_DENIED
    } else if text.contains("memory") || text.contains("allocat") {
        8 // ERROR_NOT_ENOUGH_MEMORY
    } else {
        193 // ERROR_BAD_EXE_FORMAT
    }
}

/// The program a `CreateProcess` call names: the first of
/// [`program_candidates`] there is.
#[cfg(all(test, feature = "std"))]
pub(super) fn program_path(ctx: &ApiContext, application: &[u8], command_line: &[u8]) -> Option<Vec<u8>> {
    first_program(program_candidates(ctx, application, command_line))
}

/// The first of `candidates` (from [`program_candidates`]) that is a file
/// on the drive. Touches nothing of the process's: it may run without its
/// lock.
pub(super) fn first_program(candidates: Vec<Vec<u8>>) -> Option<Vec<u8>> {
    candidates.into_iter().find(|candidate| crate::win32::crt::host_path(candidate).is_some_and(|host| host.is_file()))
}

/// The places, in the order Windows looks, where the program a
/// `CreateProcess` call names may be (`launch2546.c`, #2546): its
/// application name, against the current folder alone and as it is spelled;
/// else the start of its command line (quoted, or each run of words from
/// the shortest), each name looked for in all of [`SearchFolders`] before
/// the next. A full path is one place, `.exe` added to a name without an
/// extension, whichever of the two it is given as.
pub(super) fn program_candidates(ctx: &ApiContext, application: &[u8], command_line: &[u8]) -> Vec<Vec<u8>> {
    if !application.is_empty() {
        let name = without_quotes(application);
        let place = if is_full(&name) { with_exe(name) } else { name };
        return as_the_caller_sees(ctx, vec![crate::win32::crt::absolute(ctx, &place)]);
    }
    let mut names: Vec<Vec<u8>> = Vec::new();
    if command_line.first() == Some(&b'"') {
        let end = command_line[1..].iter().position(|&b| b == b'"').map(|i| i + 1).unwrap_or(command_line.len());
        names.push(command_line[1..end].to_vec());
    } else {
        for (index, &byte) in command_line.iter().enumerate() {
            if super::quoted_program::is_blank(byte) {
                names.push(command_line[..index].to_vec());
            }
        }
        names.push(command_line.to_vec());
    }
    let folders = SearchFolders::of(ctx);
    as_the_caller_sees(ctx, names.iter().flat_map(|name| folders.places(ctx, name)).collect())
}

/// The places where `name`, words from the start of a command line, may
/// be ([`program_candidates`] for one of its names).
pub(super) fn name_candidates(ctx: &ApiContext, name: &[u8]) -> Vec<Vec<u8>> {
    as_the_caller_sees(ctx, SearchFolders::of(ctx).places(ctx, name))
}

/// The places where [`shell_start`] looks for the program it is given:
/// ShellExecute's search is not CreateProcess's (#2400).
pub(super) fn shell_candidates(ctx: &ApiContext, name: &[u8]) -> Vec<Vec<u8>> {
    let name = with_exe(without_quotes(name));
    let mut places = vec![crate::win32::crt::absolute(ctx, &name)];
    if !is_full(&name) {
        let folders = [vec![program_folder(ctx)], system_folders(ctx)].concat();
        places.extend(folders.iter().filter(|folder| !folder.is_empty()).map(|folder| [folder.as_slice(), b"\\", &name].concat()));
    }
    as_the_caller_sees(ctx, places)
}

fn is_separator(byte: u8) -> bool {
    byte == b'\\' || byte == b'/'
}

fn without_quotes(name: &[u8]) -> Vec<u8> {
    name.iter().copied().filter(|&b| b != b'"').collect()
}

/// Whether `name` has a drive or starts at the root.
fn is_full(name: &[u8]) -> bool {
    name.contains(&b':') || name.first().copied().is_some_and(is_separator)
}

/// `name` with `.exe` added when its file has no extension (a dot in a
/// folder's name is none).
fn with_exe(mut name: Vec<u8>) -> Vec<u8> {
    let file = name.rsplit(|&b| is_separator(b)).next().unwrap_or(&name);
    if !file.contains(&b'.') {
        name.extend_from_slice(b".exe");
    }
    name
}

/// The folder of the calling process's program.
fn program_folder(ctx: &ApiContext) -> Vec<u8> {
    let shared = ctx.shared.borrow();
    let program = &shared.program_path;
    program.iter().rposition(|&b| b == b'\\').map(|end| program[..end].to_vec()).unwrap_or_default()
}

/// The caller's system folder (System32, its SysWOW64, for a 32-bit
/// program under WOW64), then SYSTEM and WINDOWS.
fn system_folders(ctx: &ApiContext) -> Vec<Vec<u8>> {
    let system = Some(crate::win32::system_directory(ctx)).filter(|&system| system != "C:\\WINDOWS\\SYSTEM");
    system.into_iter().chain(["C:\\WINDOWS\\SYSTEM", "C:\\WINDOWS"]).map(|folder| folder.as_bytes().to_vec()).collect()
}

/// Where a program named without a full path in a command line is looked
/// for, in Windows' order: the caller's program's folder, the current
/// folder, the system folders, WINDOWS, the folders of the caller's own
/// `PATH` (not of the environment the child is given). SetDllDirectory,
/// SetSearchPathMode and the child's folder change nothing (`launch2546.c`).
struct SearchFolders {
    program: Vec<u8>,
    current: Vec<u8>,
    /// `NoDefaultCurrentDirectoryInExePath` is set: the current folder is
    /// left out for a name without a backslash.
    no_current: bool,
    /// The system folders and `PATH`'s.
    rest: Vec<Vec<u8>>,
}

impl SearchFolders {
    fn of(ctx: &ApiContext) -> Self {
        let mut rest = system_folders(ctx);
        let path = crate::win32::env::get(ctx, "PATH").unwrap_or_default();
        // A relative part is one of the current folder's and an empty one is
        // that folder, also with NoDefaultCurrentDirectoryInExePath (after
        // the last `;` there is no part); quotes are taken as they are
        // written, so a part with one names nothing.
        for part in path.split_terminator(';').filter(|part| !part.contains('"')) {
            let part = if part.is_empty() { "." } else { part };
            let folder = crate::win32::crt::absolute(ctx, part.as_bytes());
            if !rest.iter().any(|known| known.eq_ignore_ascii_case(&folder)) {
                rest.push(folder);
            }
        }
        // (`env::get` borrows the shared state itself.)
        let no_current = crate::win32::env::get(ctx, "NoDefaultCurrentDirectoryInExePath").is_some();
        let current = ctx.shared.borrow().current_dir.clone();
        Self { program: program_folder(ctx), current, no_current, rest }
    }

    /// The places where `name` may be, in order.
    fn places(&self, ctx: &ApiContext, name: &[u8]) -> Vec<Vec<u8>> {
        let bare = without_quotes(name);
        let from_here = [b".\\".as_slice(), b"./", b"..\\", b"../"].iter().any(|start| bare.starts_with(start));
        if is_full(&bare) || from_here {
            return vec![crate::win32::crt::absolute(ctx, &with_exe(bare))];
        }
        // No file has a quote in its name: `x "y"` is `x` alone.
        if name.contains(&b'"') {
            return Vec::new();
        }
        let mut file = with_exe(bare);
        // `x.` is the file `x`: the dot only keeps `.exe` away.
        while file.last() == Some(&b'.') {
            file.pop();
        }
        let current = (!self.no_current || file.contains(&b'\\')).then_some(&self.current);
        let folders = [&self.program].into_iter().chain(current).chain(&self.rest);
        folders.filter(|folder| !folder.is_empty()).map(|folder| [folder.as_slice(), b"\\", &file].concat()).collect()
    }
}

/// `places` as the calling process sees them.
fn as_the_caller_sees(ctx: &ApiContext, places: Vec<Vec<u8>>) -> Vec<Vec<u8>> {
    // As the caller's file system redirector shows them (a 32-bit
    // program's System32 is SysWOW64, #37); then the same program in the
    // other system folder: OTW's built-in programs' files are in SYSTEM,
    // where a 32-bit program looking in SysWOW64 finds them, and a
    // program in the 64-bit System32 may be in SYSTEM, OTW's 64-bit
    // system folder (Firefox's 32-bit installer turns its redirector off
    // to run `$SYSDIR\\regsvr32.exe`).
    // Each spelled as GetFullPathName spells it, which is the path the
    // child's GetModuleFileName gives: OBS Studio names its QSV probe
    // `C:/Program Files/obs-studio/bin/64bit/obs-qsv-test.exe`, and the
    // probe's libvpl cuts its own path at the last backslash (#2117,
    // path2117.c).
    let paths = crate::win32::crt::Paths::of(ctx);
    places
        .into_iter()
        .flat_map(|candidate| {
            let candidate = paths.absolute(&crate::win32::crt::full_path_name(b"C:\\", &candidate));
            let other = paths.other_system_file(&candidate);
            std::iter::once(candidate).chain(other)
        })
        .collect()
}

/// `rundll32 dll,entry arguments`: load the DLL and call
/// `entry(window, instance, arguments, show)`. Returns `None` when the
/// command is another program.
pub(super) fn rundll32(ctx: &ApiContext, memory: &mut dyn GuestMemory, application: &[u8], command_line: &[u8]) -> Option<u32> {
    let line = String::from_utf8_lossy(command_line).into_owned();
    let line = line.trim();
    let (program, rest) = if let Some(quoted) = line.strip_prefix('"') {
        let end = quoted.find('"')?;
        (&quoted[..end], quoted[end + 1..].trim_start())
    } else {
        line.split_once(' ').unwrap_or((line, ""))
    };
    let program = if application.is_empty() { program.to_owned() } else { String::from_utf8_lossy(application).into_owned() };
    let file = program.rsplit(['\\', '/']).next().unwrap_or(&program).to_ascii_lowercase();
    if file != "rundll32" && file != "rundll32.exe" {
        return None;
    }
    let (dll, call) = rest.split_once(',')?;
    let (entry, arguments) = call.trim().split_once(' ').unwrap_or((call.trim(), ""));
    if std::env::var_os("OTW_TRACE_SETUP").is_some() || std::env::var_os("OTW_TRACE_THREADS").is_some() {
        eprintln!("[process] rundll32 {dll} {entry} {arguments:?}");
    }
    let Ok(module) = crate::win32::module::load_library(ctx, memory, dll.trim(), 0) else {
        return Some(1);
    };
    let find = |memory: &mut dyn GuestMemory, name: &str| {
        crate::win32::module::proc_address(ctx, memory, module, &crate::kernel::pe::ImportName::ByName(name.into()), 0)
    };
    let function = find(memory, entry).or_else(|| find(memory, &format!("{entry}A")));
    let Some(function) = function else {
        return Some(1);
    };
    // (The command line is whole, UTF-8; the A entry takes its arguments
    // in the code page, #726.)
    let arguments = crate::win32::unicode::string_to_cp(arguments);
    let text = ctx.shared.borrow_mut().heap.alloc(arguments.len() as u32 + 1).unwrap_or(0);
    let _ = memory.write_bytes(text, &[arguments.as_slice(), &[0]].concat());
    memory.call_guest(function, &[0, module, text, 1]);
    ctx.shared.borrow_mut().heap.free(text);
    Some(0)
}
