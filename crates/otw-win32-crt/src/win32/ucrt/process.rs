//! Starting programs through the C runtime (UCRT, and MSVCRT for 64-bit
//! programs): `system`, `_spawn*` / `_wspawn*`, `_exec*` / `_wexec*`,
//! `_cwait` and `_popen` / `_pclose`.
//!
//! Each of them is built on `CreateProcessW`, as the CRT's are: the
//! command line is the arguments joined with spaces (the CRT does not
//! quote them: a caller who wants an argument with spaces in one passes
//! the quotes itself), the child inherits the handles (the console and the
//! standard handles), the C runtime's descriptors (STARTUPINFO's
//! lpReserved2, `inherit`, #2145) and, unless `envp` is given, the
//! environment. The
//! program is the file the name says: the `p` variants look for it on the
//! `PATH` (when the name has no directory), all of them try the extensions
//! `.cmd`, `.bat`, `.exe` and `.com` when it has none, and a batch file
//! runs under `%COMSPEC% /c`.
//!
//! `_P_WAIT` waits for the child and returns its exit code, `_P_NOWAIT` its
//! process handle (for `_cwait`), `_P_DETACH` starts it without a console
//! and returns 0, and `_P_OVERLAY` (`_exec*`) waits and ends this process
//! with the child's code, which is how the CRT emulates replacing it.
//! `system` runs `%COMSPEC% /c command` and returns the exit code;
//! `system(NULL)` says whether there is a shell. `_popen` runs the command
//! the same way with its input or output on a pipe whose other end is the
//! returned stream; `_pclose` closes the stream and waits for the command.
//!
//! The wait is `WaitForSingleObject`'s: when the calling thread comes off
//! the CPU in it, the call is made again later and goes on from the wait
//! (`sync::made_again`), not starting the child a second time.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::sync;

const P_WAIT: u32 = 0;
const P_NOWAIT: u32 = 1;
const P_OVERLAY: u32 = 2;
const P_NOWAITO: u32 = 3;
const P_DETACH: u32 = 4;

const ENOEXEC: u32 = 8;
const ECHILD: u32 = 10;
const ENOMEM: u32 = 12;
const ENFILE: u32 = 23;

const INFINITE: u32 = u32::MAX;
const DETACHED_PROCESS: u32 = 0x8;
const CREATE_UNICODE_ENVIRONMENT: u32 = 0x400;
const STARTF_USESTDHANDLES: u32 = 0x100;

/// Slots read after the fixed arguments of a variadic function (as
/// `msvcrt64` does): the argument list and, for `e`, what follows its NULL.
const VARIADIC_SLOTS: usize = 20;

/// The extensions tried when a program's name has none, in the CRT's order.
const EXTENSIONS: [&[u8]; 4] = [b".cmd", b".bat", b".exe", b".com"];

/// A `_spawn*` / `_exec*` function: `_spawn` or `_exec` (`spawn`), with
/// `w` (wide strings), then `l` (a list of arguments) or `v` (an array),
/// `p` (search the `PATH`) and `e` (an environment).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Form {
    spawn: bool,
    wide: bool,
    list: bool,
    path: bool,
    env: bool,
}

fn form(name: &str) -> Option<Form> {
    let (spawn, wide, rest) = if let Some(rest) = name.strip_prefix("_wspawn") {
        (true, true, rest)
    } else if let Some(rest) = name.strip_prefix("_spawn") {
        (true, false, rest)
    } else if let Some(rest) = name.strip_prefix("_wexec") {
        (false, true, rest)
    } else {
        (false, false, name.strip_prefix("_exec")?)
    };
    let (list, rest) = match rest.strip_prefix('l') {
        Some(rest) => (true, rest),
        None => (false, rest.strip_prefix('v')?),
    };
    let (path, rest) = match rest.strip_prefix('p') {
        Some(rest) => (true, rest),
        None => (false, rest),
    };
    let env = match rest {
        "" => false,
        "e" => true,
        _ => return None,
    };
    Some(Form { spawn, wide, list, path, env })
}

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "system" | "_wsystem" | "_pclose" => 1,
        "_popen" | "_wpopen" => 2,
        "_cwait" | "_pipe" => 3,
        _ => {
            let form = form(name)?;
            // (mode,) program, then an array and its environment or a list.
            let fixed = if form.spawn { 2 } else { 1 };
            fixed + if form.list { VARIADIC_SLOTS } else { 1 + usize::from(form.env) }
        }
    })
}

// ── The command line, the program and the environment ───────────────────

/// The command line the CRT makes: the arguments (the first is the
/// program's name as the caller gives it) joined with spaces, unquoted.
fn pack_command_line(args: &[Vec<u16>]) -> Vec<u16> {
    let mut line = Vec::new();
    for (index, arg) in args.iter().enumerate() {
        if index > 0 {
            line.push(u16::from(b' '));
        }
        line.extend_from_slice(arg);
    }
    line
}

fn ascii(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// A string of the program's, narrow or wide, as UTF-16 units.
fn read_string(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Vec<u16> {
    if wide { wstr(memory, va) } else { unicode::ansi_to_wide(&cstr(memory, va)) }
}

/// An array of strings ended by a NULL pointer.
pub(super) fn read_array(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Vec<Vec<u16>> {
    let size = memory.ptr_size() as u64;
    let mut items = Vec::new();
    if va == 0 {
        return items;
    }
    while items.len() < 1 << 16 {
        // (The array where the program has it: above 4 GiB it was read
        // at its low half, #2247.)
        match memory.read_ptr_at(va + items.len() as u64 * size) {
            Some(string) if string != 0 => items.push(read_string(memory, string, wide)),
            _ => break,
        }
    }
    items
}

fn has_extension(name: &[u8]) -> bool {
    name.rsplit(|&b| b == b'\\' || b == b'/').next().is_some_and(|file| file.contains(&b'.'))
}

/// Whether `guest` names a file, as CreateProcess would find it: through
/// the caller's file system redirector (a 32-bit program's System32 is
/// SysWOW64), and a file in the 64-bit System32 in `SYSTEM`, OTW's 64-bit
/// system folder (`%ComSpec%`, `C:\WINDOWS\system32\cmd.exe`, #659).
fn is_file(ctx: &ApiContext, guest: &[u8]) -> bool {
    let found = |path: &[u8]| crt::resolve(ctx, path, crate::win32::security::FileOp::Read).is_ok_and(|host| host.is_file());
    if found(guest) {
        return true;
    }
    let path = crt::Paths::of(ctx).absolute(guest);
    crt::system32_in_system(&path).is_some_and(|system| found(&system))
}

/// `name` (or `name` with each extension, when it has none) as a file:
/// its absolute path.
fn existing(ctx: &ApiContext, name: &[u8]) -> Option<Vec<u8>> {
    if has_extension(name) {
        return is_file(ctx, name).then(|| crt::absolute(ctx, name));
    }
    EXTENSIONS.iter().find_map(|extension| {
        let candidate = [name, extension].concat();
        is_file(ctx, &candidate).then(|| crt::absolute(ctx, &candidate))
    })
}

/// Where the CRT finds the program `name`: as the name says when it has a
/// directory or a drive; else in the current directory and, for the `p`
/// variants, each directory of the `PATH`.
fn find_program(ctx: &ApiContext, name: &[u8], search_path: bool) -> Option<Vec<u8>> {
    if name.is_empty() {
        return None;
    }
    if name.iter().any(|&b| matches!(b, b'\\' | b'/' | b':')) {
        return existing(ctx, name);
    }
    if let Some(found) = existing(ctx, name) {
        return Some(found);
    }
    if !search_path {
        return None;
    }
    let path = crate::win32::env::get(ctx, "PATH")?;
    path.split(';').filter(|dir| !dir.is_empty()).find_map(|dir| {
        let mut candidate = unicode::string_to_ansi(dir.trim_matches('"'));
        if !matches!(candidate.last(), Some(b'\\' | b'/')) {
            candidate.push(b'\\');
        }
        candidate.extend_from_slice(name);
        existing(ctx, &candidate)
    })
}

/// The command interpreter: `%COMSPEC%` when that is a file, else
/// `cmd.exe` on the `PATH`.
fn comspec(ctx: &ApiContext) -> Option<Vec<u8>> {
    if let Some(named) = crate::win32::env::get(ctx, "COMSPEC").filter(|text| !text.is_empty()) {
        let named = unicode::string_to_ansi(&named);
        if is_file(ctx, &named) {
            return Some(named);
        }
    }
    find_program(ctx, b"cmd.exe", true)
}

fn is_batch(program: &[u8]) -> bool {
    let lower = program.to_ascii_lowercase();
    lower.ends_with(b".bat") || lower.ends_with(b".cmd")
}

// ── CreateProcessW ──────────────────────────────────────────────────────

/// What a child is started with.
struct Launch {
    application: Vec<u8>,
    command_line: Vec<u16>,
    /// `NAME=value` strings: `None` for the parent's environment.
    environment: Option<Vec<Vec<u16>>>,
    flags: u32,
    std_handles: Option<[u32; 3]>,
    /// The caller's descriptors for STARTUPINFO's lpReserved2
    /// (`inherit::block_of`, #2145): None for none (`_popen`).
    descriptors: Option<Vec<u8>>,
}

/// A KERNEL32 function that may be one of the objects other processes
/// share (pipes and handles: `ipc`) or a plain one.
pub(super) fn kernel(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
    if let Some(outcome) = crate::win32::ipc::call(ctx, memory, name, &wide) {
        return outcome.value;
    }
    win32(ctx, memory, "KERNEL32.dll", name, args)
}

fn units_bytes_nul(units: &[u16]) -> Vec<u8> {
    units.iter().chain([&0u16]).flat_map(|u| u.to_le_bytes()).collect()
}

/// The errno for a Win32 error, as the CRT maps it (BAD_EXE_FORMAT and
/// EXE_MACHINE_TYPE_MISMATCH, which `_dosmaperr` does not list, as the
/// spawn functions report them: ENOEXEC).
fn errno_of(error: u32) -> u32 {
    match error {
        193 | 216 => ENOEXEC,
        14 => ENOMEM,
        _ => dosmaperr(error),
    }
}

/// Start the child with `CreateProcessW`: its process handle (its main
/// thread's handle is closed), or the errno.
fn create_process(ctx: &ApiContext, memory: &mut dyn GuestMemory, launch: &Launch) -> Result<u32, u32> {
    let size = memory.ptr_size();
    let startup_size: u32 = if size == 8 { 104 } else { 68 };
    let (flags_at, handles_at) = if size == 8 { (60, 80) } else { (44, 56) };
    // cbReserved2 and lpReserved2.
    let (reserved_size_at, reserved_at) = if size == 8 { (66, 72) } else { (50, 52) };
    let mut blob = vec![0u8; 32 + startup_size as usize];
    // STARTUPINFOW at 32.
    blob[32..36].copy_from_slice(&startup_size.to_le_bytes());
    if let Some(handles) = launch.std_handles {
        blob[32 + flags_at..36 + flags_at].copy_from_slice(&STARTF_USESTDHANDLES.to_le_bytes());
        for (index, handle) in handles.iter().enumerate() {
            let at = 32 + handles_at + index * size as usize;
            blob[at..at + 4].copy_from_slice(&handle.to_le_bytes());
        }
    }
    let place = |blob: &mut Vec<u8>, bytes: &[u8]| {
        while blob.len() % 8 != 0 {
            blob.push(0);
        }
        let at = blob.len() as u32;
        blob.extend_from_slice(bytes);
        at
    };
    let application = place(&mut blob, &units_bytes_nul(&unicode::ansi_to_wide(&launch.application)));
    let command_line = place(&mut blob, &units_bytes_nul(&launch.command_line));
    let environment = launch.environment.as_ref().map(|strings| {
        let mut block: Vec<u16> = Vec::new();
        for string in strings {
            block.extend_from_slice(string);
            block.push(0);
        }
        block.push(0);
        if strings.is_empty() {
            block.push(0);
        }
        let bytes: Vec<u8> = block.iter().flat_map(|u| u.to_le_bytes()).collect();
        place(&mut blob, &bytes)
    });
    let descriptors = launch.descriptors.as_ref().filter(|block| !block.is_empty() && block.len() <= usize::from(u16::MAX));
    let descriptors = descriptors.map(|block| (block.len() as u16, place(&mut blob, block)));
    let va = scratch(ctx, blob.len() as u64);
    if va == 0 {
        return Err(ENOMEM);
    }
    if let Some((length, at)) = descriptors {
        blob[32 + reserved_size_at..34 + reserved_size_at].copy_from_slice(&length.to_le_bytes());
        let pointer = u64::from(va + at).to_le_bytes();
        blob[32 + reserved_at..32 + reserved_at + size as usize].copy_from_slice(&pointer[..size as usize]);
    }
    let _ = memory.write_bytes(va, &blob);
    let flags = launch.flags | if environment.is_some() { CREATE_UNICODE_ENVIRONMENT } else { 0 };
    // (application, command line, process and thread security, inherit,
    //  flags, environment, directory, STARTUPINFO, PROCESS_INFORMATION*)
    let made = kernel(
        ctx,
        memory,
        "CreateProcessW",
        &[va + application, va + command_line, 0, 0, 1, flags, environment.map_or(0, |at| va + at), 0, va + 32, va],
    );
    let error = ctx.shared.borrow().last_error;
    let process = memory.read_ptr(va).unwrap_or(0) as u32;
    let thread = memory.read_ptr(va + size).unwrap_or(0) as u32;
    release_scratch(ctx, va);
    if made == 0 {
        return Err(errno_of(error));
    }
    kernel(ctx, memory, "CloseHandle", &[thread]);
    Ok(process)
}

/// A process handle closed: its object goes (the CRT closes it after
/// `_cwait`, `_P_WAIT` and `_P_DETACH`).
fn close_process(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32) {
    // (CloseHandle closes it since #305.)
    kernel(ctx, memory, "CloseHandle", &[handle]);
}

/// Whether `handle` is a process handle of this process's.
fn is_process(ctx: &ApiContext, handle: u32) -> bool {
    let me = ctx.shared.borrow().pid;
    matches!(ctx.shared.borrow().sync.objects.get(&handle), Some(sync::Object::Process { .. }))
        || crate::win32::kobj::with(|k| k.owns(me, handle))
}

enum Waited {
    Exited(u32),
    /// The thread came off the CPU in the wait: the call is made again.
    Pending,
}

/// Wait for the child to end and take its exit code, closing its handle.
/// `call` and `key` identify the call, to go on from here when it is made
/// again after the thread came off the CPU.
fn wait_for_exit(ctx: &ApiContext, memory: &mut dyn GuestMemory, call: &'static str, key: &[u32], process: u32) -> Waited {
    let thread = memory.current_thread();
    kernel(ctx, memory, "WaitForSingleObject", &[process, INFINITE]);
    if ctx.shared.borrow().sync.waits_for_thread(thread) {
        sync::came_off_in(ctx, thread, call, key, process);
        return Waited::Pending;
    }
    let out = scratch(ctx, 8);
    kernel(ctx, memory, "GetExitCodeProcess", &[process, out]);
    let code = memory.read_u32(out).unwrap_or(0);
    release_scratch(ctx, out);
    close_process(ctx, memory, process);
    Waited::Exited(code)
}

enum Started {
    Failed(u32),
    Pending,
    /// `_P_WAIT` and `_P_OVERLAY`: the exit code.
    Exited(u32),
    /// `_P_NOWAIT`: the process handle.
    Handle(u32),
    /// `_P_DETACH`.
    Detached,
}

/// Start the child as `mode` says and, for `_P_WAIT` and `_P_OVERLAY`,
/// wait for it.
fn start(ctx: &ApiContext, memory: &mut dyn GuestMemory, call: &'static str, key: &[u32], mode: u32, launch: &Launch) -> Started {
    let thread = memory.current_thread();
    let process = match sync::made_again(ctx, thread, call, key) {
        Some(process) => process,
        None => {
            let launch = Launch {
                flags: launch.flags | if mode == P_DETACH { DETACHED_PROCESS } else { 0 },
                application: launch.application.clone(),
                command_line: launch.command_line.clone(),
                environment: launch.environment.clone(),
                std_handles: launch.std_handles,
                // The caller's descriptors, as `_spawn*` and `system`
                // hand them (`_P_DETACH`'s child gets none of the
                // standard three).
                descriptors: Some(inherit::block_of(ctx, &*memory, mode == P_DETACH)),
            };
            match create_process(ctx, memory, &launch) {
                Ok(process) => process,
                Err(errno) => return Started::Failed(errno),
            }
        }
    };
    match mode {
        P_WAIT | P_OVERLAY => match wait_for_exit(ctx, memory, call, key, process) {
            Waited::Exited(code) => Started::Exited(code),
            Waited::Pending => Started::Pending,
        },
        P_DETACH => {
            close_process(ctx, memory, process);
            Started::Detached
        }
        _ => Started::Handle(process),
    }
}

/// The first three arguments, to tell a call made again from another.
fn key_of(a: &[u64]) -> [u32; 3] {
    [0, 1, 2].map(|i| a.get(i).copied().unwrap_or(0) as u32)
}

fn fail(ctx: &ApiContext, memory: &mut dyn GuestMemory, errno: u32) -> u64 {
    set_errno(ctx, memory, errno);
    let block = errno_block(ctx, memory) + 4;
    let _ = memory.write_u32(block, errno);
    u64::MAX
}

// ── The functions ───────────────────────────────────────────────────────

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let p = |i: usize| arg(i) as u32;
    let ok = |value: u64| Some(ApiOutcome::wide(value, count));
    // An `int` result: an exit code as the CRT's `int` has it.
    let int = |code: u32| Some(ApiOutcome::wide(code as i32 as i64 as u64, count));
    match name {
        "system" | "_wsystem" => {
            let wide = name == "_wsystem";
            let shell = comspec(ctx);
            if arg(0) == 0 {
                // Whether there is a shell.
                if shell.is_none() {
                    set_errno(ctx, memory, ENOENT);
                }
                return ok(u64::from(shell.is_some()));
            }
            let Some(shell) = shell else {
                return ok(fail(ctx, memory, ENOENT));
            };
            let command = read_string(memory, arg(0), wide);
            let args = [unicode::ansi_to_wide(&shell), ascii("/c"), command];
            let launch = Launch {
                application: shell,
                command_line: pack_command_line(&args),
                environment: None,
                flags: 0,
                std_handles: None,
                descriptors: None,
            };
            match start(ctx, memory, "system", &key_of(a), P_WAIT, &launch) {
                Started::Exited(code) => int(code),
                Started::Failed(errno) => ok(fail(ctx, memory, errno)),
                _ => ok(0),
            }
        }
        "_cwait" => {
            // (&status, process handle, action): the handle comes back
            // and the exit code is in the status; the handle is closed.
            let handle = p(1);
            let key = key_of(a);
            let again = sync::made_again(ctx, memory.current_thread(), "_cwait", &key).is_some();
            if !again && !is_process(ctx, handle) {
                return ok(fail(ctx, memory, ECHILD));
            }
            match wait_for_exit(ctx, memory, "_cwait", &key, handle) {
                Waited::Exited(code) => {
                    if arg(0) != 0 {
                        let _ = memory.write_u32_at(arg(0), code);
                    }
                    ok(arg(1))
                }
                Waited::Pending => ok(0),
            }
        }
        "_popen" | "_wpopen" => popen(ctx, memory, name == "_wpopen", a, count),
        "_pipe" => ok(pipe(ctx, memory, arg(0), p(2))),
        "_pclose" => {
            // (A FILE above 4 GiB is none of OTW's streams: the one at
            // its low half and its child are left alone, #2247.)
            let Some(file) = heap_block(arg(0)) else {
                return ok(fail(ctx, memory, ECHILD));
            };
            let key = key_of(a);
            let process = match sync::made_again(ctx, memory.current_thread(), "_pclose", &key) {
                Some(process) => process,
                None => {
                    let Some(process) = state(ctx, |s| s.popen.remove(&file)) else {
                        return ok(fail(ctx, memory, ECHILD));
                    };
                    // The stream goes, and its end of the pipe: the child
                    // sees the end of its input (or a broken pipe).
                    if let Some(stream) = state(ctx, |s| s.streams.remove(&file)) {
                        if let Some(Fd::File(pipe)) = state(ctx, |s| s.fds.remove(&stream.fd)) {
                            kernel(ctx, memory, "CloseHandle", &[pipe]);
                        }
                    }
                    release(ctx, file);
                    process
                }
            };
            match wait_for_exit(ctx, memory, "_pclose", &key, process) {
                Waited::Exited(code) => int(code),
                Waited::Pending => ok(0),
            }
        }
        _ => spawn(ctx, memory, form(name)?, a, count),
    }
}

/// `_spawn*` and `_exec*`.
fn spawn(ctx: &ApiContext, memory: &mut dyn GuestMemory, form: Form, a: &[u64], count: usize) -> Option<ApiOutcome> {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let fixed = if form.spawn { 2 } else { 1 };
    let mode = if form.spawn { arg(0) as u32 } else { P_OVERLAY };
    let failed = |ctx: &ApiContext, memory: &mut dyn GuestMemory, errno: u32| Some(ApiOutcome::wide(fail(ctx, memory, errno), count));
    if !matches!(mode, P_WAIT | P_NOWAIT | P_OVERLAY | P_NOWAITO | P_DETACH) || arg(fixed - 1) == 0 {
        return failed(ctx, memory, EINVAL);
    }
    let (args, environment) = if form.list {
        // The arguments up to the NULL; for `e`, the environment is the
        // slot after it.
        let slots = a.get(fixed..).unwrap_or_default();
        let end = slots.iter().position(|&slot| slot == 0).unwrap_or(slots.len());
        let args: Vec<Vec<u16>> = slots[..end].iter().map(|&slot| read_string(memory, slot, form.wide)).collect();
        let environment = form.env.then(|| slots.get(end + 1).copied().unwrap_or(0)).filter(|&va| va != 0);
        (args, environment.map(|va| read_array(memory, va, form.wide)))
    } else {
        let args = read_array(memory, arg(fixed), form.wide);
        let environment = form.env.then(|| arg(fixed + 1)).filter(|&va| va != 0);
        (args, environment.map(|va| read_array(memory, va, form.wide)))
    };
    // The program's name, and a first argument that is not empty.
    if args.first().is_none_or(|first| first.is_empty()) {
        return failed(ctx, memory, EINVAL);
    }
    let named = unicode::wide_to_ansi(&read_string(memory, arg(fixed - 1), form.wide));
    let Some(program) = find_program(ctx, &named, form.path) else {
        return failed(ctx, memory, ENOENT);
    };
    let launch = if is_batch(&program) {
        // A batch file runs under the command interpreter: `/c file arguments`.
        let Some(shell) = comspec(ctx) else {
            return failed(ctx, memory, ENOENT);
        };
        let mut file = unicode::ansi_to_wide(&program);
        if file.contains(&u16::from(b' ')) {
            file.insert(0, u16::from(b'"'));
            file.push(u16::from(b'"'));
        }
        let mut line = vec![unicode::ansi_to_wide(&shell), ascii("/c"), file];
        line.extend(args.iter().skip(1).cloned());
        Launch { application: shell, command_line: pack_command_line(&line), environment, flags: 0, std_handles: None, descriptors: None }
    } else {
        Launch { application: program, command_line: pack_command_line(&args), environment, flags: 0, std_handles: None, descriptors: None }
    };
    match start(ctx, memory, "_spawn", &key_of(a), mode, &launch) {
        Started::Failed(errno) => failed(ctx, memory, errno),
        // `_exec*` and `_P_OVERLAY`: this process ends with the child's
        // code, without running its exit functions (`_exit`).
        Started::Exited(code) if mode == P_OVERLAY => Some(ApiOutcome { value: code, wide: None, arg_count: count, exit_code: Some(code) }),
        Started::Exited(code) => Some(ApiOutcome::wide(u64::from(code), count)),
        Started::Handle(handle) => Some(ApiOutcome::wide(u64::from(handle), count)),
        Started::Detached | Started::Pending => Some(ApiOutcome::wide(0, count)),
    }
}

/// `_pipe(fds, size, textmode)`: a pipe whose read end is `fds[0]` and
/// write end `fds[1]`, in the text mode `textmode` says (`_O_BINARY`,
/// `_O_TEXT`, ...), both handles inheritable unless `_O_NOINHERIT`; 0, or
/// -1 with errno EINVAL for no `fds`. GLib's g_spawn makes its helper's
/// report and sync pipes with it, GIMP its plug-ins' (#2083; OTW's stub
/// answered 0 and left the two ints unwritten).
fn pipe(ctx: &ApiContext, memory: &mut dyn GuestMemory, fds: u64, textmode: u32) -> u64 {
    const O_NOINHERIT: u32 = 0x80;
    if fds == 0 {
        // (The invalid-parameter handler, #2424.)
        fail(ctx, memory, EINVAL);
        invalid::report(ctx, memory);
        return u64::MAX;
    }
    // CreatePipe(&read, &write, SECURITY_ATTRIBUTES{inherit}, 0).
    let size = memory.ptr_size();
    let block = scratch(ctx, 64);
    let mut attributes = vec![0u8; 24];
    attributes[0..4].copy_from_slice(&(if size == 8 { 24u32 } else { 12 }).to_le_bytes());
    let inherit_at = if size == 8 { 16 } else { 8 };
    attributes[inherit_at..inherit_at + 4].copy_from_slice(&u32::from(textmode & O_NOINHERIT == 0).to_le_bytes());
    let _ = memory.write_bytes(block + 16, &attributes);
    let made = kernel(ctx, memory, "CreatePipe", &[block, block + 8, block + 16, 0]) != 0;
    let ends = [memory.read_ptr(block).unwrap_or(0) as u32, memory.read_ptr(block + 8).unwrap_or(0) as u32];
    release_scratch(ctx, block);
    if !made {
        return fail(ctx, memory, ENFILE);
    }
    let mode = textmode::Mode::of_open_flags(textmode).unwrap_or_default();
    let kept = if textmode & O_NOINHERIT != 0 { inherit::FNOINHERIT } else { 0 };
    let numbers = ends.map(|end| {
        let fd = new_fd(ctx, Fd::File(end));
        set_fd_mode(ctx, fd, mode);
        set_fd_flags(ctx, fd, kept);
        fd as u32
    });
    let _ = memory.write_u32_at(fds, numbers[0]);
    let _ = memory.write_u32_at(fds + 4, numbers[1]);
    0
}

/// `_popen(command, mode)`: `%COMSPEC% /c command` with its output (`"r"`)
/// or input (`"w"`) on a pipe; the stream is the other end.
fn popen(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool, a: &[u64], count: usize) -> Option<ApiOutcome> {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let null = |ctx: &ApiContext, memory: &mut dyn GuestMemory, errno: u32| {
        fail(ctx, memory, errno);
        Some(ApiOutcome::wide(0, count))
    };
    // (No command, no mode or a mode that is none: the invalid-parameter
    // handler, #2424.)
    let refused = |ctx: &ApiContext, memory: &mut dyn GuestMemory| {
        fail(ctx, memory, EINVAL);
        invalid::report(ctx, memory);
        Some(ApiOutcome::wide(0, count))
    };
    if arg(0) == 0 || arg(1) == 0 {
        return refused(ctx, memory);
    }
    let mode = read_string(memory, arg(1), wide);
    let reading = match (mode.contains(&u16::from(b'r')), mode.contains(&u16::from(b'w'))) {
        (true, false) => true,
        (false, true) => false,
        _ => return refused(ctx, memory),
    };
    let Some(shell) = comspec(ctx) else {
        return null(ctx, memory, ENOENT);
    };
    // CreatePipe(&read, &write, SECURITY_ATTRIBUTES{inherit}, 0).
    let size = memory.ptr_size();
    let block = scratch(ctx, 64);
    let mut attributes = vec![0u8; 24];
    attributes[0..4].copy_from_slice(&(if size == 8 { 24u32 } else { 12 }).to_le_bytes());
    let inherit_at = if size == 8 { 16 } else { 8 };
    attributes[inherit_at..inherit_at + 4].copy_from_slice(&1u32.to_le_bytes());
    let _ = memory.write_bytes(block + 16, &attributes);
    if kernel(ctx, memory, "CreatePipe", &[block, block + 8, block + 16, 0]) == 0 {
        release_scratch(ctx, block);
        return null(ctx, memory, EACCES);
    }
    let read_end = memory.read_ptr(block).unwrap_or(0) as u32;
    let write_end = memory.read_ptr(block + 8).unwrap_or(0) as u32;
    release_scratch(ctx, block);
    // The child's end is inherited, ours is not (else the child would
    // keep a copy that holds the pipe open).
    let (mine, theirs) = if reading { (read_end, write_end) } else { (write_end, read_end) };
    kernel(ctx, memory, "SetHandleInformation", &[mine, 1, 0]);
    // (Its own standard handles as values: the console's, or NULL for
    // none, #1224.)
    let own = {
        let shared = ctx.shared.borrow();
        [0, 1, 2].map(|index| shared.std_value(index))
    };
    let std_handles = if reading { [own[0], theirs, own[2]] } else { [theirs, own[1], own[2]] };
    let command = read_string(memory, arg(0), wide);
    let line = pack_command_line(&[unicode::ansi_to_wide(&shell), ascii("/c"), command]);
    let launch =
        Launch { application: shell, command_line: line, environment: None, flags: 0, std_handles: Some(std_handles), descriptors: None };
    let created = create_process(ctx, memory, &launch);
    // (The child has its end by now.)
    kernel(ctx, memory, "CloseHandle", &[theirs]);
    match created {
        Ok(process) => {
            let fd = new_fd(ctx, Fd::File(mine));
            let file = new_stream(ctx, memory, fd);
            state(ctx, |s| s.popen.insert(file, process));
            Some(ApiOutcome::wide(u64::from(file), count))
        }
        Err(errno) => {
            kernel(ctx, memory, "CloseHandle", &[mine]);
            null(ctx, memory, errno)
        }
    }
}

#[cfg(test)]
#[path = "pipe_tests.rs"]
mod pipe_tests;

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::{
        kobj,
        nt6::testing::{wide, x64, Sparse},
        spawn, LaunchOptions, Launcher, LauncherSlot,
    };
    use std::sync::atomic::{AtomicBool, Ordering};

    const P_WAIT: u64 = 0;
    const P_NOWAIT: u64 = 1;
    const P_OVERLAY: u64 = 2;
    const P_DETACH: u64 = 4;
    const MINUS_ONE: u64 = u64::MAX;
    const ECHILD: u32 = 10;

    /// A program the tests start: Rust code standing in for one (it gets
    /// its command line and its own process's context).
    type Program = fn(&[u8], &ApiContext) -> u32;

    /// What the launcher was asked to start.
    #[derive(Clone, Debug)]
    struct Launched {
        path: String,
        command_line: String,
        options: LaunchOptions,
    }

    thread_local! {
        static LAUNCHED: std::cell::RefCell<Vec<Launched>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    fn launched() -> Vec<Launched> {
        LAUNCHED.with(|l| l.borrow().clone())
    }

    /// Starts every program as `.0`, alongside its parent on a host thread.
    struct Programs(Program);

    impl Launcher for Programs {
        fn start(&self, parent: &ApiContext, path: &[u8], command_line: &[u8], directory: &[u8], options: LaunchOptions) -> Result<u32, String> {
            LAUNCHED.with(|l| {
                l.borrow_mut().push(Launched {
                    path: String::from_utf8_lossy(path).into_owned(),
                    command_line: String::from_utf8_lossy(command_line).into_owned(),
                    options: options.clone(),
                })
            });
            let mut child = spawn::prepare(parent, path, command_line, directory, options, false);
            let pid = child.pid;
            let program = self.0;
            let line = command_line.to_vec();
            std::thread::spawn(move || {
                let ctx = ApiContext { shared: child.state(), ..ApiContext::default() };
                while spawn::suspended(pid) {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                let code = program(&line, &ctx);
                spawn::ended(&ctx.shared, code);
            });
            Ok(pid)
        }
    }

    /// A 64-bit process (the parent) on its own drive C: with
    /// `WINDOWS\SYSTEM\CMD.EXE`, `BIN\TOOL.EXE`, `BIN\RUN.BAT` and
    /// `TOOLS\ONLY.EXE`, that starts programs as `program`.
    fn parent(name: &str, program: Program) -> (ApiContext, Sparse) {
        LAUNCHED.with(|l| l.borrow_mut().clear());
        let root = crate::win32::crt::TestDir::drive(&format!("ucrt-process-{name}")).kept();
        for file in ["WINDOWS/SYSTEM/CMD.EXE", "BIN/TOOL.EXE", "BIN/RUN.BAT", "TOOLS/ONLY.EXE"] {
            let path = root.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"MZ").unwrap();
        }
        let (ctx, memory) = x64();
        let pid = kobj::with(|k| k.new_pid(0, false));
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.pid = pid;
            shared.launcher = LauncherSlot(Some(std::rc::Rc::new(Programs(program))));
        }
        crate::win32::env::set(&ctx, "PATH", Some("C:\\NOWHERE;C:\\BIN;C:\\TOOLS"));
        (ctx, memory)
    }

    fn call(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u64]) -> u64 {
        outcome(ctx, memory, name, args).wide.unwrap_or_else(|| panic!("{name} ended the process"))
    }

    fn outcome(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u64]) -> ApiOutcome {
        let count = crate::win32::ucrt::arg_count(name).unwrap_or_else(|| panic!("{name} has no argument count"));
        let mut all = args.to_vec();
        all.resize(all.len().max(count), 0);
        crate::win32::ucrt::call(ctx, memory, name, &all).unwrap_or_else(|| panic!("{name} not handled"))
    }

    fn errno(ctx: &ApiContext, memory: &mut Sparse) -> u32 {
        let at = call(ctx, memory, "_errno", &[]) as u32;
        memory.read_u32(at).unwrap()
    }

    /// A narrow string at `va`.
    fn text(memory: &mut Sparse, va: u32, text: &str) -> u64 {
        memory.write_bytes(va, text.as_bytes()).unwrap();
        memory.write_bytes(va + text.len() as u32, &[0]).unwrap();
        va as u64
    }

    fn wtext(memory: &mut Sparse, va: u32, string: &str) -> u64 {
        memory.write_bytes(va, &wide(string)).unwrap();
        va as u64
    }

    /// A NULL-terminated array of narrow strings at `va` (strings above it).
    fn argv(memory: &mut Sparse, va: u32, items: &[&str]) -> u64 {
        for (index, item) in items.iter().enumerate() {
            let string = text(memory, va + 0x100 + 0x40 * index as u32, item);
            memory.write_u64(va + 8 * index as u32, string).unwrap();
        }
        memory.write_u64(va + 8 * items.len() as u32, 0).unwrap();
        va as u64
    }

    fn wargv(memory: &mut Sparse, va: u32, items: &[&str]) -> u64 {
        for (index, item) in items.iter().enumerate() {
            let string = wtext(memory, va + 0x100 + 0x40 * index as u32, item);
            memory.write_u64(va + 8 * index as u32, string).unwrap();
        }
        memory.write_u64(va + 8 * items.len() as u32, 0).unwrap();
        va as u64
    }

    fn seven(_: &[u8], _: &ApiContext) -> u32 {
        7
    }

    // ── Argument counts ──

    #[test]
    fn the_functions_are_registered_with_their_argument_counts() {
        for (name, count) in [
            ("system", 1), ("_wsystem", 1), ("_pclose", 1), ("_popen", 2), ("_wpopen", 2), ("_cwait", 3),
            ("_spawnv", 3), ("_spawnvp", 3), ("_spawnve", 4), ("_spawnvpe", 4),
            ("_wspawnv", 3), ("_wspawnvp", 3), ("_wspawnve", 4), ("_wspawnvpe", 4),
            ("_execv", 2), ("_execvp", 2), ("_execve", 3), ("_execvpe", 3),
            ("_wexecv", 2), ("_wexecvp", 2), ("_wexecve", 3), ("_wexecvpe", 3),
        ] {
            assert_eq!(crate::win32::ucrt::arg_count(name), Some(count), "{name}");
        }
        // The variadic ones: the fixed arguments and slots for the rest.
        for name in ["_spawnl", "_spawnlp", "_spawnle", "_spawnlpe", "_wspawnl", "_wspawnlpe", "_execl", "_execlp", "_execle", "_execlpe", "_wexecl", "_wexeclpe"] {
            assert!(crate::win32::ucrt::arg_count(name).unwrap() > 6, "{name}");
        }
        // MinGW's MSVCRT has them under the same names.
        assert!(crate::win32::msvcrt64::arg_count("_spawnvp").is_some() && crate::win32::msvcrt64::arg_count("_popen").is_some());
        assert_eq!(crate::win32::ucrt::arg_count("_spawnx"), None);
        assert_eq!(crate::win32::ucrt::arg_count("_wspawn"), None);
    }

    // ── The command line ──

    #[test]
    fn the_command_line_is_the_arguments_joined_with_spaces_unquoted() {
        // The CRT does not quote: a caller who wants an argument with
        // spaces in one passes the quotes itself.
        let line = |args: &[&str]| String::from_utf16_lossy(&pack_command_line(&args.iter().map(|a| a.encode_utf16().collect::<Vec<u16>>()).collect::<Vec<_>>()));
        assert_eq!(line(&["tool", "a", "b"]), "tool a b");
        assert_eq!(line(&["tool", "a b", "\"c d\""]), "tool a b \"c d\"");
        assert_eq!(line(&["tool"]), "tool");
        assert_eq!(line(&["tool", ""]), "tool ");
        assert_eq!(line(&[]), "");
    }

    // ── system ──

    #[test]
    fn system_runs_the_command_interpreter_with_c_and_returns_its_exit_code() {
        let (ctx, mut m) = parent("system", seven);
        let command = text(&mut m, 0x1000, "echo hi there");
        assert_eq!(call(&ctx, &mut m, "system", &[command]), 7);
        let started = launched();
        assert_eq!(started.len(), 1);
        // (A 64-bit program: %ComSpec% is System32's cmd, #659, which is
        // OTW's SYSTEM one.)
        assert!(started[0].path.eq_ignore_ascii_case("C:\\WINDOWS\\SYSTEM\\CMD.EXE"), "{}", started[0].path);
        assert_eq!(started[0].command_line, "C:\\WINDOWS\\system32\\cmd.exe /c echo hi there");
        assert!(started[0].options.inherit, "the child inherits the handles (the console and standard handles)");
        assert_eq!(started[0].options.std_handles, None, "its standard handles are its parent's");
    }

    /// #659: a 32-bit program under WOW64 is told `ComSpec` is System32's
    /// cmd; `system` finds it through its file system redirector, in
    /// SysWOW64, and starts it by that name (CreateProcess's redirector
    /// takes it there too), not OTW's SYSTEM one, its 64-bit System32.
    #[test]
    fn a_wow64_programs_system_finds_its_comspec_in_syswow64() {
        let _parent = parent("comspec-wow64", seven);
        let root = crate::win32::crt::drive_root();
        std::fs::create_dir_all(root.join("WINDOWS/SysWOW64")).unwrap();
        std::fs::write(root.join("WINDOWS/SysWOW64/cmd.exe"), b"MZ").unwrap();
        let (ctx, _) = crate::win32::nt6::testing::x86();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.needs_nt = true;
            shared.pid = kobj::with(|k| k.new_pid(0, false));
            shared.launcher = LauncherSlot(Some(std::rc::Rc::new(Programs(seven))));
        }
        assert_eq!(crate::win32::env::get(&ctx, "ComSpec").as_deref(), Some("C:\\WINDOWS\\system32\\cmd.exe"));
        assert_eq!(comspec(&ctx).as_deref(), Some(b"C:\\WINDOWS\\system32\\cmd.exe".as_slice()));
        // A 64-bit program finds the same name in SYSTEM, its System32.
        let (x64, _) = x64();
        assert_eq!(comspec(&x64).as_deref(), Some(b"C:\\WINDOWS\\system32\\cmd.exe".as_slice()));
        std::fs::remove_file(root.join("WINDOWS/SYSTEM/CMD.EXE")).unwrap();
        assert_ne!(comspec(&x64).as_deref(), Some(b"C:\\WINDOWS\\system32\\cmd.exe".as_slice()), "not there");
        // (The WOW64 program still finds SysWOW64's.)
        assert_eq!(comspec(&ctx).as_deref(), Some(b"C:\\WINDOWS\\system32\\cmd.exe".as_slice()));
    }

    /// #671: `cmd.exe` found on a WOW64 program's own PATH (`_spawnlp`,
    /// not %ComSpec%) is System32's, which its redirector makes SysWOW64's:
    /// PATH starts with `%SystemRoot%\system32` as on 64-bit Windows, not
    /// with OTW's SYSTEM, the 64-bit System32. A 64-bit program finds the
    /// same name in SYSTEM.
    #[test]
    fn a_wow64_program_finds_cmd_on_its_path_in_syswow64() {
        let _parent = parent("path-wow64", seven);
        let root = crate::win32::crt::drive_root();
        std::fs::create_dir_all(root.join("WINDOWS/SysWOW64")).unwrap();
        std::fs::write(root.join("WINDOWS/SysWOW64/cmd.exe"), b"MZ").unwrap();
        let (ctx, _) = crate::win32::nt6::testing::x86();
        ctx.shared.borrow_mut().needs_nt = true;
        assert_eq!(find_program(&ctx, b"cmd.exe", true).as_deref(), Some(b"C:\\WINDOWS\\system32\\cmd.exe".as_slice()));
        // What CreateProcess then starts: SysWOW64's, through the redirector.
        assert_eq!(crate::win32::crt::Paths::of(&ctx).absolute(b"C:\\WINDOWS\\system32\\cmd.exe"), b"C:\\WINDOWS\\SysWOW64\\cmd.exe");
        let (x64, _) = x64();
        x64.shared.borrow_mut().needs_nt = true;
        assert_eq!(find_program(&x64, b"cmd.exe", true).as_deref(), Some(b"C:\\WINDOWS\\system32\\cmd.exe".as_slice()));
        // Without System32 on it, the 64-bit one in SYSTEM, as before.
        crate::win32::env::set(&ctx, "PATH", Some("C:\\WINDOWS\\SYSTEM"));
        assert_eq!(find_program(&ctx, b"cmd.exe", true).as_deref(), Some(b"C:\\WINDOWS\\SYSTEM\\cmd.exe".as_slice()));
    }

    #[test]
    fn wsystem_takes_a_wide_command() {
        let (ctx, mut m) = parent("wsystem", seven);
        let command = wtext(&mut m, 0x1000, "dir \u{e9}");
        assert_eq!(call(&ctx, &mut m, "_wsystem", &[command]), 7);
        assert!(launched()[0].command_line.starts_with("C:\\WINDOWS\\system32\\cmd.exe /c dir "), "{}", launched()[0].command_line);
    }

    #[test]
    fn system_uses_comspec_and_system_null_says_whether_a_shell_exists() {
        let (ctx, mut m) = parent("comspec", seven);
        assert_ne!(call(&ctx, &mut m, "system", &[0]), 0, "COMSPEC names a shell that is there");
        assert_eq!(launched().len(), 0, "system(NULL) starts nothing");
        // A COMSPEC that is not a file, and no CMD.EXE on the PATH.
        crate::win32::env::set(&ctx, "COMSPEC", Some("C:\\NOWHERE\\CMD.EXE"));
        crate::win32::env::set(&ctx, "PATH", Some("C:\\NOWHERE"));
        assert_eq!(call(&ctx, &mut m, "system", &[0]), 0);
        let command = text(&mut m, 0x1000, "echo");
        assert_eq!(call(&ctx, &mut m, "system", &[command]), MINUS_ONE, "-1");
        assert_eq!(errno(&ctx, &mut m), ENOENT);
        // Without COMSPEC the shell is found on the PATH.
        crate::win32::env::set(&ctx, "COMSPEC", None);
        crate::win32::env::set(&ctx, "PATH", Some("C:\\NOWHERE;C:\\WINDOWS\\SYSTEM"));
        assert_ne!(call(&ctx, &mut m, "system", &[0]), 0);
        assert_eq!(call(&ctx, &mut m, "system", &[command]), 7);
        assert!(launched()[0].path.eq_ignore_ascii_case("C:\\WINDOWS\\SYSTEM\\CMD.EXE"));
    }

    // ── _spawn* ──

    #[test]
    fn spawnv_waits_and_returns_the_exit_code() {
        let (ctx, mut m) = parent("spawnv", seven);
        let program = text(&mut m, 0x1000, "C:\\BIN\\TOOL.EXE");
        let args = argv(&mut m, 0x2000, &["tool", "a b", "-c"]);
        assert_eq!(call(&ctx, &mut m, "_spawnv", &[P_WAIT, program, args]), 7);
        let started = launched();
        assert!(started[0].path.eq_ignore_ascii_case("C:\\BIN\\TOOL.EXE"));
        // argv[0] as given, the others after it, no quotes added.
        assert_eq!(started[0].command_line, "tool a b -c");
        assert!(started[0].options.inherit);
        // The parent's environment (what it put there with _putenv).
        crate::win32::env::set(&ctx, "SPAWN_TEST", Some("yes"));
        assert_eq!(call(&ctx, &mut m, "_spawnv", &[P_WAIT, program, args]), 7);
        let environment = launched()[1].options.environment.clone().unwrap();
        assert!(environment.contains(&"SPAWN_TEST=yes".to_string()), "{environment:?}");
    }

    #[test]
    fn wspawnv_takes_wide_strings() {
        let (ctx, mut m) = parent("wspawnv", seven);
        let program = wtext(&mut m, 0x1000, "C:\\BIN\\TOOL.EXE");
        let args = wargv(&mut m, 0x2000, &["tool", "\u{e9}t\u{e9}"]);
        assert_eq!(call(&ctx, &mut m, "_wspawnv", &[P_WAIT, program, args]), 7);
        assert!(launched()[0].path.eq_ignore_ascii_case("C:\\BIN\\TOOL.EXE"));
        assert!(launched()[0].command_line.starts_with("tool "));
    }

    #[test]
    fn spawnl_takes_its_arguments_in_the_call_up_to_the_null() {
        let (ctx, mut m) = parent("spawnl", seven);
        let program = text(&mut m, 0x1000, "C:\\BIN\\TOOL.EXE");
        let (arg0, arg1) = (text(&mut m, 0x1100, "tool"), text(&mut m, 0x1200, "x"));
        // (mode, program, "tool", "x", NULL, then what the caller left in the slots)
        assert_eq!(call(&ctx, &mut m, "_spawnl", &[P_WAIT, program, arg0, arg1, 0, 0x1234, 0x5678]), 7);
        assert_eq!(launched()[0].command_line, "tool x");
        // The environment version: the array after the NULL.
        let environment = argv(&mut m, 0x3000, &["A=1", "B=2"]);
        assert_eq!(call(&ctx, &mut m, "_spawnle", &[P_WAIT, program, arg0, arg1, 0, environment]), 7);
        assert_eq!(launched()[1].command_line, "tool x");
        assert_eq!(launched()[1].options.environment, Some(vec!["A=1".to_string(), "B=2".to_string()]));
    }

    #[test]
    fn spawnve_gives_the_child_the_environment_it_is_given() {
        let (ctx, mut m) = parent("spawnve", seven);
        let program = text(&mut m, 0x1000, "C:\\BIN\\TOOL.EXE");
        let args = argv(&mut m, 0x2000, &["tool"]);
        let environment = argv(&mut m, 0x3000, &["ONE=1", "TWO=2"]);
        assert_eq!(call(&ctx, &mut m, "_spawnve", &[P_WAIT, program, args, environment]), 7);
        assert_eq!(launched()[0].options.environment, Some(vec!["ONE=1".to_string(), "TWO=2".to_string()]));
        // A wide environment, too.
        let (wprogram, wargs, wenvironment) = (wtext(&mut m, 0x4000, "C:\\BIN\\TOOL.EXE"), wargv(&mut m, 0x5000, &["tool"]), wargv(&mut m, 0x6000, &["W=\u{e9}"]));
        assert_eq!(call(&ctx, &mut m, "_wspawnve", &[P_WAIT, wprogram, wargs, wenvironment]), 7);
        assert_eq!(launched()[1].options.environment.as_ref().map(Vec::len), Some(1));
    }

    #[test]
    fn the_p_variants_search_the_path_and_the_others_do_not() {
        let (ctx, mut m) = parent("path", seven);
        let tool = text(&mut m, 0x1000, "tool");
        let args = argv(&mut m, 0x2000, &["tool"]);
        // No directory in the name and no p: only the current directory.
        assert_eq!(call(&ctx, &mut m, "_spawnv", &[P_WAIT, tool, args]), MINUS_ONE);
        assert_eq!(errno(&ctx, &mut m), ENOENT);
        assert_eq!(launched().len(), 0);
        // With p: the PATH's directories in order; ".EXE" added.
        assert_eq!(call(&ctx, &mut m, "_spawnvp", &[P_WAIT, tool, args]), 7);
        assert!(launched()[0].path.eq_ignore_ascii_case("C:\\BIN\\TOOL.EXE"), "{}", launched()[0].path);
        let only = text(&mut m, 0x1100, "only");
        assert_eq!(call(&ctx, &mut m, "_spawnvp", &[P_WAIT, only, args]), 7);
        assert!(launched()[1].path.eq_ignore_ascii_case("C:\\TOOLS\\ONLY.EXE"));
        // A name with a directory is not searched for on the PATH.
        let elsewhere = text(&mut m, 0x1200, "BIN\\ONLY");
        assert_eq!(call(&ctx, &mut m, "_spawnvp", &[P_WAIT, elsewhere, args]), MINUS_ONE);
        // The current directory comes first.
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.current_dir = b"C:\\TOOLS".to_vec();
        }
        assert_eq!(call(&ctx, &mut m, "_spawnv", &[P_WAIT, only, args]), 7, "no p: the current directory");
        assert!(launched()[2].path.eq_ignore_ascii_case("C:\\TOOLS\\ONLY.EXE"));
        // The p and e variant.
        let environment = argv(&mut m, 0x3000, &["A=1"]);
        assert_eq!(call(&ctx, &mut m, "_spawnvpe", &[P_WAIT, tool, args, environment]), 7);
        assert!(launched()[3].path.eq_ignore_ascii_case("C:\\BIN\\TOOL.EXE"));
        // The list form: _spawnlp.
        let arg0 = text(&mut m, 0x1300, "tool");
        assert_eq!(call(&ctx, &mut m, "_spawnlp", &[P_WAIT, tool, arg0, 0]), 7);
        assert!(launched()[4].path.eq_ignore_ascii_case("C:\\BIN\\TOOL.EXE"));
    }

    #[test]
    fn a_batch_file_runs_through_the_command_interpreter() {
        let (ctx, mut m) = parent("batch", seven);
        let batch = text(&mut m, 0x1000, "run");
        let args = argv(&mut m, 0x2000, &["run", "x"]);
        assert_eq!(call(&ctx, &mut m, "_spawnvp", &[P_WAIT, batch, args]), 7);
        let started = launched();
        assert!(started[0].path.eq_ignore_ascii_case("C:\\WINDOWS\\SYSTEM\\CMD.EXE"), "{}", started[0].path);
        assert!(started[0].command_line.starts_with("C:\\WINDOWS\\system32\\cmd.exe /c "), "{}", started[0].command_line);
        assert!(started[0].command_line.to_ascii_lowercase().ends_with("\\bin\\run.bat x"), "{}", started[0].command_line);
    }

    #[test]
    fn spawn_fails_with_the_errno_the_crt_gives() {
        let (ctx, mut m) = parent("errors", seven);
        let program = text(&mut m, 0x1000, "C:\\BIN\\TOOL.EXE");
        let args = argv(&mut m, 0x2000, &["tool"]);
        // An unknown mode.
        assert_eq!(call(&ctx, &mut m, "_spawnv", &[9, program, args]), MINUS_ONE);
        assert_eq!(errno(&ctx, &mut m), EINVAL);
        // No program, no arguments, or an empty first argument.
        assert_eq!(call(&ctx, &mut m, "_spawnv", &[P_WAIT, 0, args]), MINUS_ONE);
        assert_eq!(errno(&ctx, &mut m), EINVAL);
        assert_eq!(call(&ctx, &mut m, "_spawnv", &[P_WAIT, program, 0]), MINUS_ONE);
        assert_eq!(errno(&ctx, &mut m), EINVAL);
        let empty = argv(&mut m, 0x3000, &[]);
        assert_eq!(call(&ctx, &mut m, "_spawnv", &[P_WAIT, program, empty]), MINUS_ONE);
        // A program that is not there.
        let missing = text(&mut m, 0x1100, "C:\\BIN\\NONE.EXE");
        assert_eq!(call(&ctx, &mut m, "_spawnv", &[P_WAIT, missing, args]), MINUS_ONE);
        assert_eq!(errno(&ctx, &mut m), ENOENT);
        assert_eq!(launched().len(), 0);
    }

    #[test]
    fn nowait_gives_a_process_handle_at_once_and_cwait_waits_for_it() {
        static OPEN: AtomicBool = AtomicBool::new(false);
        fn held(_: &[u8], _: &ApiContext) -> u32 {
            while !OPEN.load(Ordering::SeqCst) {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            9
        }
        let (ctx, mut m) = parent("nowait", held);
        let program = text(&mut m, 0x1000, "C:\\BIN\\TOOL.EXE");
        let args = argv(&mut m, 0x2000, &["tool"]);
        let handle = call(&ctx, &mut m, "_spawnv", &[P_NOWAIT, program, args]);
        assert!(handle != MINUS_ONE && handle != 0, "it came back while the child runs: {handle:#x}");
        OPEN.store(true, Ordering::SeqCst);
        // _cwait(&status, handle, 0): the handle comes back, the exit code in the status.
        m.write_u32(0x4000, 0xFFFF).unwrap();
        assert_eq!(call(&ctx, &mut m, "_cwait", &[0x4000, handle, 0]), handle);
        assert_eq!(m.read_u32(0x4000), Some(9));
        // The handle is closed by then: waiting again is an error.
        assert_eq!(call(&ctx, &mut m, "_cwait", &[0x4000, handle, 0]), MINUS_ONE);
        assert_eq!(errno(&ctx, &mut m), ECHILD);
        // (A null status pointer is allowed.)
        let again = call(&ctx, &mut m, "_spawnv", &[P_NOWAIT, program, args]);
        assert_eq!(call(&ctx, &mut m, "_cwait", &[0, again, 0]), again);
    }

    #[test]
    fn detach_closes_the_handle_and_returns_zero() {
        let (ctx, mut m) = parent("detach", seven);
        let program = text(&mut m, 0x1000, "C:\\BIN\\TOOL.EXE");
        let args = argv(&mut m, 0x2000, &["tool"]);
        assert_eq!(call(&ctx, &mut m, "_spawnv", &[P_DETACH, program, args]), 0);
        let flags = launched()[0].options.creation_flags;
        assert_eq!(flags & 0x8, 0x8, "DETACHED_PROCESS: no console of its own, none of its parent's");
    }

    #[test]
    fn overlay_and_exec_run_the_child_and_end_the_process_with_its_code() {
        let (ctx, mut m) = parent("overlay", seven);
        let program = text(&mut m, 0x1000, "C:\\BIN\\TOOL.EXE");
        let args = argv(&mut m, 0x2000, &["tool", "x"]);
        let ended = outcome(&ctx, &mut m, "_spawnv", &[P_OVERLAY, program, args]);
        assert_eq!(ended.exit_code, Some(7));
        let ended = outcome(&ctx, &mut m, "_execv", &[program, args]);
        assert_eq!(ended.exit_code, Some(7));
        assert_eq!(launched()[1].command_line, "tool x");
        // _execvp searches the PATH; _execl takes a list.
        let tool = text(&mut m, 0x1100, "tool");
        assert_eq!(outcome(&ctx, &mut m, "_execvp", &[tool, args]).exit_code, Some(7));
        let arg0 = text(&mut m, 0x1200, "tool");
        assert_eq!(outcome(&ctx, &mut m, "_execl", &[program, arg0, 0]).exit_code, Some(7));
        let environment = argv(&mut m, 0x3000, &["E=1"]);
        assert_eq!(outcome(&ctx, &mut m, "_execle", &[program, arg0, 0, environment]).exit_code, Some(7));
        assert_eq!(launched()[4].options.environment, Some(vec!["E=1".to_string()]));
        assert_eq!(outcome(&ctx, &mut m, "_execve", &[program, args, environment]).exit_code, Some(7));
        assert_eq!(outcome(&ctx, &mut m, "_execlp", &[tool, arg0, 0]).exit_code, Some(7));
        assert_eq!(outcome(&ctx, &mut m, "_execvpe", &[tool, args, environment]).exit_code, Some(7));
        assert_eq!(outcome(&ctx, &mut m, "_execlpe", &[tool, arg0, 0, environment]).exit_code, Some(7));
        // A failed exec returns -1 and goes on.
        let missing = text(&mut m, 0x1300, "C:\\BIN\\NONE.EXE");
        let failed = outcome(&ctx, &mut m, "_execv", &[missing, args]);
        assert_eq!((failed.wide, failed.exit_code), (Some(MINUS_ONE), None));
        assert_eq!(errno(&ctx, &mut m), ENOENT);
    }

    // ── _popen / _pclose ──

    #[test]
    fn popen_read_gives_what_the_child_writes_and_pclose_its_exit_code() {
        fn writes(_: &[u8], ctx: &ApiContext) -> u32 {
            assert_eq!(fd_write(ctx, &mut crate::win32::heap::NoGuestMemory, 1, b"first line\nsecond\n"), Some(18));
            3
        }
        let (ctx, mut m) = parent("popen-read", writes);
        let (command, mode) = (text(&mut m, 0x1000, "dir /b"), text(&mut m, 0x1100, "rt"));
        let stream = call(&ctx, &mut m, "_popen", &[command, mode]);
        assert_ne!(stream, 0);
        let started = launched();
        assert_eq!(started[0].command_line, "C:\\WINDOWS\\system32\\cmd.exe /c dir /b");
        let handles = started[0].options.std_handles.expect("its standard handles are given");
        assert!(handles[1] != 0 && handles[0] == -10i32 as u32 && handles[2] == -12i32 as u32, "output on the pipe, input and error the console's: {handles:?}");
        assert_eq!(call(&ctx, &mut m, "fgets", &[0x5000, 64, stream]), 0x5000);
        assert_eq!(crate::win32::read_cstr(&mut m, 0x5000), b"first line\n");
        assert_eq!(call(&ctx, &mut m, "fgets", &[0x5000, 64, stream]), 0x5000);
        assert_eq!(crate::win32::read_cstr(&mut m, 0x5000), b"second\n");
        assert_eq!(call(&ctx, &mut m, "fgets", &[0x5000, 64, stream]), 0, "the end of the child's output");
        assert_eq!(call(&ctx, &mut m, "_pclose", &[stream]), 3);
        // The stream is gone.
        assert_eq!(call(&ctx, &mut m, "_pclose", &[stream]), MINUS_ONE);
        assert_eq!(errno(&ctx, &mut m), ECHILD);
    }

    #[test]
    fn a_read_of_a_popen_stream_waits_for_all_it_asks_for() {
        fn slowly(_: &[u8], ctx: &ApiContext) -> u32 {
            assert_eq!(fd_write(ctx, &mut crate::win32::heap::NoGuestMemory, 1, b"ab"), Some(2));
            std::thread::sleep(std::time::Duration::from_millis(50));
            assert_eq!(fd_write(ctx, &mut crate::win32::heap::NoGuestMemory, 1, b"cd"), Some(2));
            0
        }
        let (ctx, mut m) = parent("popen-slow", slowly);
        let (command, mode) = (text(&mut m, 0x1000, "slow"), text(&mut m, 0x1100, "r"));
        let stream = call(&ctx, &mut m, "_popen", &[command, mode]);
        // A short read of a pipe is not the end of the stream.
        assert_eq!(call(&ctx, &mut m, "fread", &[0x5000, 1, 4, stream]), 4);
        assert_eq!(crate::win32::read_cstr(&mut m, 0x5000)[..4], *b"abcd");
        assert_eq!(call(&ctx, &mut m, "feof", &[stream]), 0);
        assert_eq!(call(&ctx, &mut m, "fread", &[0x5000, 1, 4, stream]), 0);
        assert_ne!(call(&ctx, &mut m, "feof", &[stream]), 0);
        assert_eq!(call(&ctx, &mut m, "_pclose", &[stream]), 0);
    }

    #[test]
    fn popen_write_feeds_the_childs_input_until_pclose() {
        fn counts(_: &[u8], ctx: &ApiContext) -> u32 {
            let mut total = 0;
            while let Some(bytes) = fd_read(ctx, &mut crate::win32::heap::NoGuestMemory, 0, 64).filter(|b| !b.is_empty()) {
                total += bytes.len() as u32;
            }
            total
        }
        let (ctx, mut m) = parent("popen-write", counts);
        let (command, mode) = (text(&mut m, 0x1000, "sort"), text(&mut m, 0x1100, "w"));
        let stream = call(&ctx, &mut m, "_popen", &[command, mode]);
        assert_ne!(stream, 0);
        let handles = launched()[0].options.std_handles.expect("its standard handles are given");
        assert!(handles[0] != 0 && handles[1] == -11i32 as u32 && handles[2] == -12i32 as u32, "{handles:?}");
        let data = text(&mut m, 0x5000, "abcdef");
        assert_eq!(call(&ctx, &mut m, "fwrite", &[data, 1, 6, stream]), 6);
        assert_eq!(call(&ctx, &mut m, "fputs", &[data, stream]), 0);
        // Closing the pipe ends the child's input: it counts 12 bytes.
        assert_eq!(call(&ctx, &mut m, "_pclose", &[stream]), 12);
    }

    #[test]
    fn wpopen_and_a_mode_that_is_neither_read_nor_write() {
        let (ctx, mut m) = parent("popen-modes", seven);
        let (command, bad) = (text(&mut m, 0x1000, "dir"), text(&mut m, 0x1100, "x"));
        assert_eq!(call(&ctx, &mut m, "_popen", &[command, bad]), 0);
        assert_eq!(errno(&ctx, &mut m), EINVAL);
        assert_eq!(call(&ctx, &mut m, "_popen", &[command, 0]), 0);
        assert_eq!(launched().len(), 0);
        let (wcommand, wmode) = (wtext(&mut m, 0x2000, "dir"), wtext(&mut m, 0x2100, "rb"));
        let stream = call(&ctx, &mut m, "_wpopen", &[wcommand, wmode]);
        assert_ne!(stream, 0);
        assert_eq!(call(&ctx, &mut m, "_pclose", &[stream]), 7);
        // A stream that did not come from _popen.
        let name = text(&mut m, 0x3000, "C:\\BIN\\TOOL.EXE");
        let mode = text(&mut m, 0x3100, "r");
        let file = call(&ctx, &mut m, "fopen", &[name, mode]);
        assert_ne!(file, 0);
        assert_eq!(call(&ctx, &mut m, "_pclose", &[file]), MINUS_ONE);
        assert_eq!(errno(&ctx, &mut m), ECHILD);
    }

    #[test]
    fn popen_fails_when_there_is_no_shell() {
        let (ctx, mut m) = parent("popen-noshell", seven);
        crate::win32::env::set(&ctx, "COMSPEC", Some("C:\\NOWHERE\\CMD.EXE"));
        crate::win32::env::set(&ctx, "PATH", Some("C:\\NOWHERE"));
        let (command, mode) = (text(&mut m, 0x1000, "dir"), text(&mut m, 0x1100, "r"));
        assert_eq!(call(&ctx, &mut m, "_popen", &[command, mode]), 0);
        assert_eq!(errno(&ctx, &mut m), ENOENT);
    }
}
