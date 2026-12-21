//! The programs a program starts (`CreateProcess`, `ShellExecute`): each
//! runs on its own, alongside the one that started it, as on Windows. The
//! call returns at once with handles to the new process; waiting on them
//! waits for its end, and `GetExitCodeProcess` says `STILL_ACTIVE` until
//! then.
//!
//! What both runners do the same lives here: the new process's id, the
//! handles it inherits (kept by number) and its standard handles, who it
//! runs as, its environment, and the headless runner's scripted input,
//! which the new program takes over and gives back when it ends. Each
//! runner then runs the program its own way: the Linux runner on a host
//! thread of its own (`vm::NestedLauncher`), the kernel as a task of its
//! own (`baremetal`'s `KernelLauncher`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{cell::RefCell, collections::VecDeque, rc::Rc};

use crate::win32::{kobj, security::Token, ApiContext, LaunchOptions, SharedState};

/// The headless runner's scripted input (`OTW_INPUT`), as one program
/// leaves it: the commands to come and the wait under way.
#[derive(Debug, Default)]
pub struct Script {
    pub commands: VecDeque<String>,
    pub wait: u32,
    pub until: Option<std::time::Instant>,
}

impl Script {
    /// Whether anything is left of it: commands, or a wait under way.
    pub fn has_input(&self) -> bool {
        !self.commands.is_empty() || self.wait != 0 || self.until.is_some()
    }
}

/// The headless runner's first program ended: wait while the programs
/// it (or they) started hold the scripted input it lent them, so that a
/// launcher which starts the real program and exits (Firefox restarting
/// itself, an installer's self-extractor) does not end the run before the
/// script is played (#87). Without input lent, it returns at once; the
/// script's `q` still ends everything.
pub fn wait_for_script_holders(poll: std::time::Duration) {
    loop {
        let since = kobj::generation();
        if !kobj::with(|k| k.script_held()) {
            return;
        }
        kobj::wait_change(since, poll);
    }
}

/// A new run of the headless runner: its first program (process 1, as the
/// last run's was) starts with none of the scripted input the last run's
/// programs gave back to process 1 (#383: a test that runs one installer
/// after another in one process).
///
/// Nor is it the parent of what the last run's process 1 started and left
/// running (#761): the new process only has the old one's id. Those
/// programs are orphans, as on Windows once their parent has ended, so
/// they are not its family: it neither hands them its script because
/// their window is in front (`script_destination`) nor lets them take the
/// foreground as its children. A Notepad++ that the last run's installer
/// started from its Finish page was handed the next run's whole script,
/// and the Notepad++ that run started never got its Alt+F4. And the user
/// starts the new program: the desktop has the foreground, not a window
/// the last run left, so the new program's window takes it.
pub fn new_run() {
    kobj::with(new_run_in);
}

fn new_run_in(k: &mut kobj::Kernel) {
    k.scripts.remove(&1);
    for (&pid, process) in k.processes.iter_mut() {
        if pid != 1 && process.parent == 1 {
            process.parent = 0;
        }
    }
    k.set_foreground(0, 0);
}

/// What a run of the headless runner does, once its first program
/// (process 1) has ended, with the programs it started (or they did) that
/// still run (#762). On Windows a program's children outlive it: nothing
/// ends them with it. What ends them is whoever ran the program, as a
/// job object with JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE does for a test
/// harness or a build tool. Left running, they ran on into the next run
/// in the same host process: a Notepad++ an installer's Finish page
/// started was handed the next run's script (#761).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Leftovers {
    /// The run ends with its first program, and what that left running
    /// is stopped ([`stop_leftovers`]), as a job object ends its
    /// processes.
    #[default]
    Stop,
    /// The run lasts until every program the first one started (or they
    /// did) has ended on its own ([`wait_for_descendants`]); those created
    /// suspended and never resumed are then stopped.
    Wait,
    /// Left running: the caller decides (`otw-vm --run`, which waits for
    /// them itself and then ends the host process).
    Leave,
}

/// The exit code of a program a run stopped ([`Leftovers::Stop`]): 1, as
/// Task Manager's End task gives.
pub const STOPPED_EXIT_CODE: u32 = 1;

/// The programs the run's first program (process 1) started, and those
/// they started, that have not ended (suspended ones too): (id, file
/// name), by id.
pub fn leftovers_in(k: &kobj::Kernel) -> Vec<(u32, String)> {
    let mut found: Vec<(u32, String)> = k
        .processes
        .iter()
        .filter(|&(&pid, p)| pid != 1 && p.exit.is_none() && crate::win32::foreground::descends(k, pid, 1))
        .map(|(&pid, p)| (pid, p.image.clone()))
        .collect();
    found.sort_unstable();
    found
}

/// End what the run's first program left running ([`leftovers_in`]),
/// as TerminateProcess ends a process: each exits with
/// [`STOPPED_EXIT_CODE`], its threads stop where they next may, its
/// handles close. Returns them.
pub fn stop_leftovers_in(k: &mut kobj::Kernel) -> Vec<(u32, String)> {
    let left = leftovers_in(k);
    for &(pid, _) in &left {
        if let Some(process) = k.processes.get_mut(&pid) {
            process.terminated = true;
        }
        if k.end(pid, STOPPED_EXIT_CODE) {
            k.close_all(pid);
        }
    }
    left
}

/// The run's first program ended and the run ends with it
/// ([`Leftovers::Stop`]): stop what it left running, saying what was
/// stopped. Returns their ids; their threads stop on their own as they
/// see it, and their runner lets them go ([`unreleased`]: the caller
/// waits for that).
pub fn stop_leftovers() -> Vec<u32> {
    let stopped = kobj::with(stop_leftovers_in);
    kobj::notify();
    for (pid, name) in &stopped {
        eprintln!("[process] the run's first program ended: stopping {} (process {pid:#x}), which it left running", if name.is_empty() { "a program" } else { name });
        crate::win32::procs::forget(*pid);
    }
    stopped.into_iter().map(|(pid, _)| pid).collect()
}

/// Those of `pids` that their runner has not let go yet (`ended_pid`):
/// one stopped but not yet let go may still give back what it held of
/// the script, to whatever runs as process 1 by then. (On the Linux
/// runner it is let go as its host thread unwinds out of its program's
/// code, #770.)
pub fn unreleased_in(k: &kobj::Kernel, pids: &[u32]) -> Vec<u32> {
    pids.iter().copied().filter(|pid| k.processes.get(pid).is_some_and(|p| !p.released)).collect()
}

/// [`unreleased_in`], of the kernel objects.
pub fn unreleased(pids: &[u32]) -> Vec<u32> {
    kobj::with(|k| unreleased_in(k, pids))
}

/// The headless runner's first program (process 1) ended: wait until
/// every program it started, and those they started, has ended too, as
/// on Windows, where a launcher that starts the real program and exits
/// (Firefox's) does not end the real program (#238). Programs created
/// suspended and never resumed are not waited for.
pub fn wait_for_descendants(poll: std::time::Duration) {
    let mut last = Vec::new();
    loop {
        let since = kobj::generation();
        let running = kobj::with(|k| k.descendants_running(1));
        if running.is_empty() {
            return;
        }
        if trace() && running != last {
            eprintln!("[process] the first program ended; waiting for {running:#x?}");
        }
        last = running;
        kobj::wait_change(since, poll);
    }
}

/// A program about to start, with what it takes from its parent.
pub struct Child {
    pub pid: u32,
    /// Its parent's helper (a browser's content process): no input of its
    /// own, and the registry file is its parent's to save.
    pub helper: bool,
    pub path: Vec<u8>,
    pub command_line: Vec<u8>,
    pub directory: Vec<u8>,
    token: Token,
    environment: Option<Vec<String>>,
    screen: (i32, i32),
    script: Option<Script>,
    std_handles: [u32; 3],
    /// Its parent's standard handles duplicated (a console program's only).
    std_handles_duplicated: bool,
    /// Its parent's open files it inherits (those marked inheritable, or
    /// listed), kept by number (WiX's Burn passes its own file, opened
    /// inheritable, to the copy of itself it starts as
    /// `-burn.filehandle.*`), and the parent's next handle number.
    files: Vec<(u32, std::fs::File, Vec<u8>)>,
    /// Its parent's NUL devices it gets, by number, with their path.
    null_devices: Vec<(u32, Vec<u8>)>,
    next_handle: u32,
    /// The events, mutexes and semaphores it inherited: by the numbers
    /// they have in its parent, which are below `kobj::FIRST_HANDLE` (the
    /// parent made them its own first, #296), so the child knows them as
    /// shared from the start.
    sync_handles: Vec<u32>,
    /// The process and thread handles it inherited, by their numbers in
    /// its parent, as it sees them (#299).
    objects: Vec<(u32, crate::win32::sync::Object)>,
    /// Its own handles that stay inheritable (to its children in turn).
    own_inheritable: Vec<u32>,
    /// The clipboard of its parent's session, which it shares.
    clipboard: crate::win32::clipboard::SystemClipboard,
    /// Its parent is a program for Windows NT (`SharedState::started_by_nt`).
    started_by_nt: bool,
}

/// Whether the program at `path` (on drive C:) is a 64-bit one; an error
/// when it is not a program that can run (CreateProcess fails then, as on
/// Windows).
pub fn image_is64(path: &[u8]) -> Result<bool, String> {
    let file = path.rsplit(|&b| b == b'\\').next().unwrap_or(path);
    if builtin_program(&String::from_utf8_lossy(file)).is_some() {
        // OTW's own, built in (`vm::Vm::from_drive`).
        return Ok(false);
    }
    let host = crate::win32::crt::host_path(path).ok_or_else(|| "not on a drive".to_string())?;
    let bytes = std::fs::read(&host).map_err(|error| error.to_string())?;
    headers_are_64bit(&bytes).ok_or_else(|| "invalid PE image: no PE header".to_string())
}

/// Whether the program CreateProcess starts is a 64-bit one: what
/// CreateProcess already read of it (`LaunchOptions::image64`), else read
/// now ([`image_is64`]).
pub fn child_is64(path: &[u8], options: &LaunchOptions) -> Result<bool, String> {
    match options.image64 {
        Some(is64) => Ok(is64),
        None => image_is64(path),
    }
}

/// What CreateProcess reads of a program's file before it starts it, read
/// once: whether it is a 64-bit program (as [`image_is64`] says) and, when
/// `elevation` asks, the program as User Account Control sees it. The disk
/// work of starting a process; it touches nothing of the process's, so it
/// runs without the parent's lock (#106).
pub struct Probe {
    pub is64: Result<bool, String>,
    pub elevation: Option<crate::win32::security::elevation::Program>,
}

/// `by_nt`: the caller is a program for Windows NT (`SharedState::started_by_nt`).
pub fn probe(path: &[u8], elevation: bool, command_line: &[u8], directory: &[u8], by_nt: bool) -> Probe {
    let name = String::from_utf8_lossy(path).into_owned();
    let file = path.rsplit(|&b| b == b'\\').next().unwrap_or(path);
    let host = crate::win32::crt::host_path(path);
    let file = String::from_utf8_lossy(file).into_owned();
    if builtin_program(&file).is_some() {
        // OTW's own, built in (`vm::Vm::from_drive`), as wide as it is
        // for this command line.
        let elevation = elevation.then(|| host.and_then(|host| crate::win32::security::elevation::Program::read(&name, &host))).flatten();
        return Probe { is64: Ok(builtin_is64(path, command_line, directory, by_nt)), elevation };
    }
    let Some(host) = host else {
        return Probe { is64: Err("not on a drive".to_string()), elevation: None };
    };
    let bytes = match std::fs::read(&host) {
        Ok(bytes) => bytes,
        Err(error) => return Probe { is64: Err(error.to_string()), elevation: None },
    };
    let is64 = headers_are_64bit(&bytes).ok_or_else(|| "invalid PE image: no PE header".to_string());
    let elevation = elevation
        .then(|| crate::kernel::pe::PeImage::parse(bytes).ok().map(|image| crate::win32::security::elevation::Program::of(&name, &image)))
        .flatten();
    Probe { is64, elevation }
}

/// Whether a program file's headers say it is a 64-bit (PE32+) program;
/// None if they are not a PE program's.
pub fn headers_are_64bit(bytes: &[u8]) -> Option<bool> {
    if bytes.get(..2)? != b"MZ" {
        return None;
    }
    let pe = u32::from_le_bytes(bytes.get(0x3C..0x40)?.try_into().ok()?) as usize;
    if bytes.get(pe..pe.checked_add(4)?)? != b"PE\0\0" {
        return None;
    }
    // The optional header's magic, after the 20-byte file header.
    let magic = pe.checked_add(24)?;
    match u16::from_le_bytes(bytes.get(magic..magic + 2)?.try_into().ok()?) {
        0x20B => Some(true),
        0x10B => Some(false),
        _ => None,
    }
}

/// The processor a kernel runs programs on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cpu {
    X64,
    Arm64,
}

impl Cpu {
    pub fn name(self) -> &'static str {
        match self {
            Cpu::X64 => "x64",
            Cpu::Arm64 => "ARM64",
        }
    }
}

/// This kernel's processor, whose programs alone it runs; None when OTW
/// runs hosted (its CPU runner takes any).
pub const THIS_CPU: Option<Cpu> = if cfg!(feature = "std") {
    None
} else if cfg!(target_arch = "aarch64") {
    Some(Cpu::Arm64)
} else {
    Some(Cpu::X64)
};

/// The machine field of a PE program's file header; None for a file that
/// is no PE program.
pub fn pe_machine(bytes: &[u8]) -> Option<u16> {
    if bytes.get(..2)? != b"MZ" {
        return None;
    }
    let pe = u32::from_le_bytes(bytes.get(0x3C..0x40)?.try_into().ok()?) as usize;
    if bytes.get(pe..pe.checked_add(4)?)? != b"PE\0\0" {
        return None;
    }
    Some(u16::from_le_bytes(bytes.get(pe + 4..pe + 6)?.try_into().ok()?))
}

/// The kind of processor a PE machine value is made for, as people call it.
pub fn machine_name(machine: u16) -> &'static str {
    match machine {
        crate::kernel::pe::IMAGE_FILE_MACHINE_I386 => "x86",
        crate::kernel::pe::IMAGE_FILE_MACHINE_AMD64 => "x64",
        crate::kernel::pe::IMAGE_FILE_MACHINE_ARM64 => "ARM64",
        0x01C0 | 0x01C4 => "ARM",
        _ => "another kind of",
    }
}

/// The machine of the program in `bytes` (its headers) when a kernel on
/// `cpu` cannot run it, as the kernel's loader would refuse it
/// (`ArchProcess::supports_image`): on ARM64 every program but an ARM64
/// one (x86 and x64 programs need a translator OTW does not have yet,
/// #1314), on x64 an ARM64 one. None when it runs, or is no PE program.
pub fn other_machine(bytes: &[u8], cpu: Cpu) -> Option<u16> {
    let machine = pe_machine(bytes)?;
    let arm64 = machine == crate::kernel::pe::IMAGE_FILE_MACHINE_ARM64 && headers_are_64bit(bytes)?;
    match cpu {
        Cpu::Arm64 => (!arm64).then_some(machine),
        Cpu::X64 => arm64.then_some(machine),
    }
}

/// Why CreateProcess does not start a program of `machine` on `cpu`: the
/// launcher's error, which the call answers with ERROR_BAD_EXE_FORMAT
/// (193, "%1 is not a valid Win32 application.") as Windows does for an
/// image it cannot run.
pub fn other_machine_error(path: &[u8], machine: u16, cpu: Cpu) -> String {
    format!(
        "{} is not a valid Win32 application here: it is made for {} processors, and this computer has an {} processor",
        String::from_utf8_lossy(path),
        machine_name(machine),
        cpu.name()
    )
}

/// What the shell shows when asked to start a program of `machine` on
/// `cpu`: its title (the program's name) and its text, naming the program
/// and the kind of processor it is made for.
pub fn other_machine_notice(name: &str, machine: u16, cpu: Cpu) -> (String, String) {
    let made_for = machine_name(machine);
    let mut text = format!(
        "{name} can't run on this computer. It is made for {made_for} processors, and this computer has an {} processor.",
        cpu.name()
    );
    if cpu == Cpu::Arm64 && matches!(made_for, "x86" | "x64") {
        text.push_str(" OTW on ARM64 does not run x86 or x64 programs yet; look for an ARM64 version of it.");
    } else {
        text.push_str(" Look for a version of it made for this computer.");
    }
    (String::from(name), text)
}

/// The machine of the program at guest path `path` when this kernel
/// cannot run it ([`other_machine`]); only its headers are read. None
/// hosted, for a built-in program, or for a file that is not there or no
/// PE program (starting it fails its own way).
pub fn other_machine_at(path: &[u8]) -> Option<(u16, Cpu)> {
    use std::io::Read;
    let cpu = THIS_CPU?;
    let file = path.rsplit(|&b| b == b'\\').next().unwrap_or(path);
    if builtin_program(&String::from_utf8_lossy(file)).is_some() {
        return None;
    }
    let host = crate::win32::crt::host_path(path)?;
    let mut head = vec![0u8; 4096];
    let mut file = std::fs::File::open(&host).ok()?;
    let mut read = 0;
    while read < head.len() {
        match file.read(&mut head[read..]) {
            Ok(0) | Err(_) => break,
            Ok(n) => read += n,
        }
    }
    head.truncate(read);
    Some((other_machine(&head, cpu)?, cpu))
}

/// The launcher's check before it starts the program at `path`: an error
/// (CreateProcess and ShellExecute fail with ERROR_BAD_EXE_FORMAT then)
/// for a program this kernel's processor cannot run, rather than a
/// process that starts and fails unseen.
pub fn refuse_other_machine(path: &[u8]) -> Result<(), String> {
    match other_machine_at(path) {
        Some((machine, cpu)) => Err(other_machine_error(path, machine, cpu)),
        None => Ok(()),
    }
}

/// Whether a 64-bit program `parent` starts is its helper: a 64-bit child
/// it shares handles with (a browser's content processes talk to theirs
/// through pipes while both run). Others are programs in their own right.
///
/// What counts is a channel: a pipe, a section, a file. An event, mutex or
/// semaphore it inherits is a signal ("cancel", "I am still running"),
/// which a program in its own right is handed as well; and since #291/#296
/// every inheritable one is a `kobj` handle, which before was a channel
/// only, so counting them would make helpers of children that never were.
pub fn is_helper(parent: &ApiContext, child64: bool, options: &LaunchOptions) -> bool {
    if options.standalone || !child64 || !parent.shared.borrow().x64 || !options.inherit {
        return false;
    }
    let parent_pid = parent.shared.borrow().pid;
    let channel = |k: &kobj::Kernel, h: u32| k.sync_kind(parent_pid, h).is_none();
    match &options.handles {
        Some(handles) => kobj::with(|k| handles.iter().any(|&h| k.owns(parent_pid, h) && channel(k, h))),
        None => kobj::with(|k| k.inheritable(parent_pid).into_iter().any(|h| channel(k, h))),
    }
}

/// Whether `handle` is one of this process's own (not a `kobj` handle):
/// a file, or a process, thread or other object of `sync`.
pub fn is_own(ctx: &ApiContext, handle: u32) -> bool {
    let shared = ctx.shared.borrow();
    shared.files.contains_key(&handle) || shared.file_paths.contains_key(&handle) || shared.sync.objects.contains_key(&handle)
}

/// Mark (or unmark) a handle of this process's own inheritable: a child
/// started with bInheritHandles gets it at its number (#298, #299).
pub fn set_own_inheritable(ctx: &ApiContext, handle: u32, inherit: bool) {
    let mut shared = ctx.shared.borrow_mut();
    if inherit {
        shared.own_inheritable.insert(handle);
    } else {
        shared.own_inheritable.remove(&handle);
    }
}

/// A standard handle value that means the console (none of its own).
fn is_console(handle: u32) -> bool {
    handle == 0 || (-12..=-10).contains(&(handle as i32))
}

/// Make the new process: its id, the handles it inherits, its standard
/// handles, its token and environment, and (unless it is a helper) the
/// scripted input, which its parent lends it until it ends.
pub fn prepare(parent: &ApiContext, path: &[u8], command_line: &[u8], directory: &[u8], options: LaunchOptions, helper: bool) -> Child {
    // A service's process is nobody's child (`services`).
    let parent_pid = if options.service { 0 } else { parent.shared.borrow().pid };
    // The events, mutexes and semaphores in the list of handles it gets
    // are shared from now on (#291).
    for &handle in options.handles.iter().flatten().filter(|_| options.inherit) {
        crate::win32::sync::share(parent, handle);
    }
    let (pid, sync_handles) = kobj::with(|k| {
        let pid = k.new_pid(parent_pid, options.suspended);
        if let Some(process) = k.processes.get_mut(&pid) {
            process.image = String::from_utf8_lossy(path.rsplit(|&b| b == b'\\').next().unwrap_or(path)).into_owned();
        }
        let mut sync_handles = Vec::new();
        if options.inherit {
            let handles = options.handles.clone().unwrap_or_else(|| k.inheritable(parent_pid));
            for handle in handles {
                // Inherited handles keep their numbers.
                if k.owns(parent_pid, handle) {
                    k.duplicate(parent_pid, handle, pid, Some(handle));
                    if k.inheritable(parent_pid).contains(&handle) {
                        k.set_inheritable(pid, handle, true);
                    }
                    if k.sync_kind(pid, handle).is_some() {
                        sync_handles.push(handle);
                    }
                }
            }
        }
        (pid, sync_handles)
    });
    // Its standard handles (`std1209.c`, #1209): the values STARTUPINFO
    // names, or else its parent's, when it inherits handles (each the
    // child's only if it inherited it); none when it does not, and none
    // of its parent's in a console of its own or none (it gets the
    // console's). A console program that inherits nothing gets its
    // parent's own standard handles duplicated (a window program does
    // not: `console::process_starting`).
    const CONSOLE_FLAGS: u32 = 0x8 | 0x10 | 0x0800_0000; // DETACHED_PROCESS, CREATE_NEW_CONSOLE, CREATE_NO_WINDOW
    let duplicated = options.std_handles.is_none() && !options.inherit && options.creation_flags & CONSOLE_FLAGS == 0;
    let wanted = match options.std_handles {
        Some(handles) if options.inherit => handles,
        None if options.creation_flags & CONSOLE_FLAGS != 0 => [0; 3],
        None if options.inherit || duplicated => parent.shared.borrow().std_handles,
        _ => [0; 3],
    };
    // The parent's own handles it gets: those marked inheritable, or
    // those listed (PROC_THREAD_ATTRIBUTE_HANDLE_LIST), when it lets the
    // child inherit handles. A file opened without an inheritable
    // SECURITY_ATTRIBUTES stays the parent's alone (#298).
    let own: Vec<u32> = if options.inherit {
        match &options.handles {
            Some(handles) => handles.clone(),
            None => parent.shared.borrow().own_inheritable.iter().copied().collect(),
        }
    } else {
        Vec::new()
    };
    let std_handles = wanted.map(|handle| std_handle_for(parent, parent_pid, pid, handle, duplicated));
    // What it gets of a console.
    crate::win32::console::child_created(parent_pid, pid, options.creation_flags, options.hidden, options.title.clone());
    // (A service takes none of the caller's scripted input.)
    let lent = !helper && !options.service;
    if lent {
        // What a program it started before gave back comes first.
        reclaim_script(parent);
    }
    // Its parent's process and thread handles (#299).
    let objects: Vec<(u32, crate::win32::sync::Object)> =
        own.iter().filter_map(|&handle| Some((handle, crate::win32::sync::handed_down(parent, handle)?))).collect();
    // The NUL devices it inherits, and those among its parent's standard
    // handles duplicated for it (by the same number).
    let null_devices: Vec<(u32, u32, Vec<u8>)> = own
        .iter()
        .map(|&handle| (handle, handle))
        .chain(wanted.into_iter().zip(std_handles).filter(|_| duplicated))
        .filter(|&(handle, _)| handle != 0 && crate::win32::crt::is_null_handle(parent, handle))
        .filter_map(|(handle, theirs)| Some((handle, theirs, parent.shared.borrow().file_paths.get(&handle)?.clone())))
        .collect();
    let mut state = parent.shared.borrow_mut();
    // The parent's files (the two share each file's position, as
    // inherited handles do): its own, and those another process passed
    // it (`ipc::adopt_files`) that the child now has in `kobj` too.
    let files = if options.inherit {
        state
            .files
            .iter()
            .filter(|&(handle, _)| own.contains(handle) || kobj::with(|k| k.owns(pid, *handle)))
            .filter_map(|(&handle, file)| {
                let path = state.file_paths.get(&handle).cloned().unwrap_or_default();
                file.try_clone().ok().map(|file| (handle, file, path))
            })
            .collect()
    } else {
        Vec::new()
    };
    // Each is the same open file as its parent's, with its access and
    // share mode: it stands in the way of other opens, of a rename and of
    // a delete until the child closes it or ends, the parent's closed or
    // not (`share1198.c`, #1198).
    for (handle, _, _) in &files {
        crate::win32::shares::with(|s| s.duplicate((state.pid, *handle), (pid, *handle)));
    }
    // What stays inheritable in the child, as in its parent.
    let own_inheritable = own
        .iter()
        .map(|&handle| (handle, handle))
        .chain(null_devices.iter().map(|&(handle, theirs, _)| (handle, theirs)))
        .filter(|(handle, _)| state.own_inheritable.contains(handle))
        .map(|(_, theirs)| theirs)
        .collect();
    let null_devices = null_devices.into_iter().map(|(_, theirs, path)| (theirs, path)).collect();
    let next_handle = state.next_handle;
    // (A service's process is started by the service control manager.)
    let started_by_nt = !options.service && (state.x64 || state.needs_nt);
    // It runs as its parent (or elevated, as the user agreed).
    let token = state.pending_token.take().unwrap_or_else(|| state.token.clone());
    // In an AppContainer (SECURITY_CAPABILITIES), as its lowbox token.
    let token = match &options.sandbox.app_container {
        Some(app_container) => {
            if std::env::var_os("OTW_TRACE_ACCESS").is_some() {
                eprintln!(
                    "[access] {}: started in AppContainer {}{} with {} capabilities",
                    String::from_utf8_lossy(path),
                    app_container.package,
                    if app_container.lpac { " (less privileged)" } else { "" },
                    app_container.capabilities.len()
                );
            }
            token.lowbox(app_container.clone())
        }
        None => token,
    };
    crate::win32::security::handles::register_process(pid, &token);
    let script = lent.then(|| {
        state.gui.script_lent = true;
        Script {
            // (Read now if it was not yet.)
            commands: std::mem::take(crate::win32::user::script(&mut state.gui)),
            wait: std::mem::take(&mut state.gui.script_wait),
            until: state.gui.script_until.take(),
        }
    });
    if let Some(script) = script.as_ref().filter(|_| trace()) {
        eprintln!("[process] {pid:#x} takes the input from {parent_pid:#x}: {:?} (waits {})", script.commands, script.wait);
    }
    if script.as_ref().is_some_and(Script::has_input) {
        kobj::with(|k| k.script_holders.insert(pid));
    }
    Child {
        clipboard: state.clipboard.system.clone(),
        pid,
        helper,
        path: path.to_vec(),
        command_line: command_line.to_vec(),
        directory: directory.to_vec(),
        token,
        environment: options.environment,
        screen: state.gui.screen,
        script,
        std_handles,
        std_handles_duplicated: duplicated,
        files,
        null_devices,
        next_handle,
        sync_handles,
        objects,
        own_inheritable,
        started_by_nt,
    }
}

/// The child's handle for standard handle `handle` of its parent
/// (`std1209.c`, #1209); 0 (the console) for the console's.
/// Not `duplicate`d: the same value, which is the child's handle only
/// when it inherited it (a file is then the one open file with one share
/// mode: `share1198.c`, #1198), else no handle (ERROR_INVALID_HANDLE). `duplicate`: a handle of the child's
/// own to the same pipe or file, inheritable when the parent's is.
fn std_handle_for(parent: &ApiContext, parent_pid: u32, pid: u32, handle: u32, duplicate: bool) -> u32 {
    if is_console(handle) || crate::win32::console::is_console(parent, handle) {
        return 0;
    }
    if !duplicate {
        return handle;
    }
    // NUL: another number (`prepare` gives it the device).
    if crate::win32::crt::is_null_handle(parent, handle) {
        return parent.shared.borrow_mut().alloc_handle() | 0x0070_0000;
    }
    let inheritable = parent.shared.borrow().own_inheritable.contains(&handle);
    if let Some(own) = kobj::with(|k| {
        let own = k.duplicate(parent_pid, handle, pid, None)?;
        k.set_inheritable(pid, own, k.inheritable(parent_pid).contains(&handle));
        Some(own)
    }) {
        return own;
    }
    // A file of the parent's own: the child gets the same open file.
    let file = {
        let shared = parent.shared.borrow();
        shared.files.get(&handle).and_then(|f| f.try_clone().ok()).map(|f| (f, shared.file_paths.get(&handle).cloned().unwrap_or_default()))
    };
    match file {
        Some((file, path)) => kobj::with(|k| {
            let own = k.create(pid, kobj::Object::File { file: std::sync::Arc::new(file), path });
            k.set_inheritable(pid, own, inheritable);
            own
        }),
        None => handle,
    }
}

impl Child {
    /// The new process's Win32 state (made on the thread that runs it).
    pub fn state(&mut self) -> Rc<RefCell<SharedState>> {
        let shared = Rc::new(RefCell::new(SharedState::default()));
        {
            let mut state = shared.borrow_mut();
            state.pid = self.pid;
            state.helper = self.helper;
            state.token = self.token.clone();
            state.gui.screen = self.screen;
            // (Some even when empty: none would read OTW_INPUT afresh.)
            state.gui.script = Some(VecDeque::new());
            // What it is lent waits for it where its parent can take it back
            // while it has not looked for input yet (#134: WiX Burn's
            // elevated engine never does; its parent's window is the
            // foreground one).
            if let Some(script) = self.script.take() {
                kobj::with(|k| {
                    k.scripts.insert(self.pid, script);
                });
                HANDED_OVER.store(true, std::sync::atomic::Ordering::SeqCst);
                state.gui.script_lent = true;
            }
            state.std_handles = self.std_handles;
            state.std_handles_duplicated = self.std_handles_duplicated;
            state.clipboard.system = self.clipboard.clone();
            for (handle, file, path) in self.files.drain(..) {
                state.files.insert(handle, file);
                state.file_paths.insert(handle, path);
            }
            for (handle, path) in self.null_devices.drain(..) {
                state.file_paths.insert(handle, path);
            }
            state.next_handle = state.next_handle.max(self.next_handle);
            state.started_by_nt = self.started_by_nt;
            for &handle in &self.sync_handles {
                state.sync.inherited(self.pid, handle);
            }
            for (handle, object) in self.objects.drain(..) {
                state.sync.inherit_object(handle, object);
            }
            state.own_inheritable.extend(self.own_inheritable.drain(..));
            if let Some(block) = &self.environment {
                crate::win32::env::set_given(&mut state.env, block, &self.token);
            }
        }
        shared
    }
}

fn trace() -> bool {
    std::env::var_os("OTW_TRACE_THREADS").is_some()
}

/// Whether process `pid` was created suspended and waits to be resumed.
pub fn suspended(pid: u32) -> bool {
    kobj::with(|k| k.processes.get(&pid).is_some_and(|p| p.suspended && p.exit.is_none()))
}

/// Process `shared` ended with `code`: what is left of the scripted input
/// goes back to its parent (or the nearest ancestor still running), its
/// exit code to those who wait for it, and its handles are closed.
pub fn ended(shared: &Rc<RefCell<SharedState>>, code: u32) {
    // What a program it started gave back goes on up with the rest.
    reclaim(shared);
    let (pid, script) = {
        let mut state = shared.borrow_mut();
        let script = (!state.helper).then(|| Script {
            commands: state.gui.script.take().unwrap_or_default(),
            wait: std::mem::take(&mut state.gui.script_wait),
            until: state.gui.script_until.take(),
        });
        (state.pid, script)
    };
    if let Some(script) = script.as_ref().filter(|_| trace()) {
        eprintln!("[process] {pid:#x} gives back the input: {:?} (waits {})", script.commands, script.wait);
    }
    ended_pid(pid, code, script);
}

/// Process `pid` ended with `code`: what the rest of the system keeps of
/// it goes (its exit code to those who wait for it, its handles closed),
/// with `script` given back. Needs nothing of the process's own state: the
/// bare-metal kernel ends so a process it gave up in the middle of a call,
/// whose state is no one's to look at (#349).
pub fn ended_pid(pid: u32, code: u32, script: Option<Script>) {
    crate::win32::security::handles::process_ended(pid);
    crate::win32::remote::close(pid);
    kobj::with(|k| {
        if let Some(script) = script {
            k.give_back_script(pid, script);
        }
        k.end(pid, code);
        k.close_all(pid);
        if let Some(process) = k.processes.get_mut(&pid) {
            process.released = true;
        }
    });
    crate::win32::console::process_ended(pid);
    crate::win32::services::process_ended(pid);
    kobj::notify();
}

/// What was left of a given-up process's Win32 state once its runner was
/// dropped ([`free_left`], #370).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Left {
    /// Nothing: the runner held the last handles, and the state went with
    /// them.
    Freed,
    /// `holders` handles were left, on the stacks of its stopped threads
    /// (a call given up in the middle of a service keeps one): the state
    /// was emptied in its place, a new one's few bytes left behind.
    Emptied { holders: usize },
}

/// Free what is left of the Win32 state of process given up in the middle
/// of a call (#349), once its runner, which held the first thread's
/// handles, was dropped (#370). Its stopped threads' stacks may still
/// hold handles (and borrows) that are never dropped: the state is then
/// emptied where it stands, everything it held freed, so it never stays
/// for good. The rest of the system let the process go by its id when it
/// was given up ([`ended_pid`]): nothing outside the process looks at it.
///
/// # Safety
/// Every thread of the process has stopped for good: nothing on their
/// stacks (a handle, a borrow of the state) is ever used again.
pub unsafe fn free_left(state: &std::rc::Weak<RefCell<SharedState>>) -> Left {
    // SAFETY: the caller's.
    unsafe { free_left_into(state, SharedState::default) }
}

/// [`free_left`], the emptied state put in its place made by `empty`
/// (only if there is a state left to empty).
///
/// # Safety
/// As [`free_left`].
unsafe fn free_left_into(state: &std::rc::Weak<RefCell<SharedState>>, empty: impl FnOnce() -> SharedState) -> Left {
    let Some(shared) = state.upgrade() else { return Left::Freed };
    let holders = Rc::strong_count(&shared) - 1;
    // A borrow taken by a stopped thread is never given back: the state
    // is replaced past it (see above).
    // SAFETY: the caller's.
    let old = unsafe { core::ptr::replace(shared.as_ptr(), empty()) };
    drop(old);
    Left::Emptied { holders }
}

/// Take back the scripted input a program this one started has given back
/// (it ended). Whether this process now has it.
pub fn reclaim_script(ctx: &ApiContext) -> bool {
    reclaim(&ctx.shared)
}

/// A script was handed over to a running process ([`hand_over`]): one
/// that holds the script looks for more.
static HANDED_OVER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The scripted input goes where the keyboard goes: to the foreground
/// window's process (#134). Before this process feeds input command
/// `command`, whether to hand the script over instead: to the process
/// with the foreground window when that is not this one but one of its
/// family (it started this one, or this one started it), such as a WiX
/// Burn user interface whose elevated engine (with no window on show) was
/// lent the script when it started. Returns the process to hand it to.
pub fn script_destination(k: &crate::win32::kobj::Kernel, me: u32, command: &str) -> Option<u32> {
    let input = matches!(command.split_whitespace().next(), Some("m" | "d" | "u" | "rd" | "ru" | "k" | "kd" | "ku"));
    let fg = k.foreground;
    if !input || fg.pid == 0 || fg.hwnd == 0 || fg.pid == me || !k.running(fg.pid) {
        return None;
    }
    let family = crate::win32::foreground::descends(k, fg.pid, me) || crate::win32::foreground::descends(k, me, fg.pid);
    family.then_some(fg.pid)
}

/// Hand what is left of this process's scripted input (`command` first)
/// to process `to` (see [`script_destination`]); this one waits for it to
/// come back, as when it lends it to a child.
pub fn hand_over(ctx: &ApiContext, to: u32, command: String) {
    let (me, script) = {
        let mut shared = ctx.shared.borrow_mut();
        let mut commands = shared.gui.script.take().unwrap_or_default();
        commands.push_front(command);
        shared.gui.script = Some(VecDeque::new());
        shared.gui.script_lent = true;
        let script = Script { commands, wait: std::mem::take(&mut shared.gui.script_wait), until: shared.gui.script_until.take() };
        (shared.pid, script)
    };
    if trace() || std::env::var_os("OTW_TRACE_INPUT").is_some() {
        eprintln!("[process] {me:#x} hands the input to {to:#x}, whose window is the foreground one: {:?}", script.commands);
    }
    kobj::with(|k| {
        k.script_holders.insert(to);
        let slot = k.scripts.entry(to).or_default();
        // What it has meanwhile (nothing, as only one process holds it)
        // comes after.
        let later = std::mem::take(&mut slot.commands);
        slot.commands = script.commands;
        slot.commands.extend(later);
        slot.wait = script.wait;
        slot.until = script.until;
        k.wake_messages(to);
    });
    HANDED_OVER.store(true, std::sync::atomic::Ordering::SeqCst);
}

/// This process lent the script, but its window is the foreground one: it
/// takes back what a process it started was lent and has not taken up
/// (that one has not looked for input since it started: WiX Burn's
/// elevated engine, with only a 0 x 0 window, never does). Whether it has
/// the script now.
pub fn take_back_unclaimed(ctx: &ApiContext) -> bool {
    let me = ctx.shared.borrow().pid;
    let script = kobj::with(|k| {
        let fg = k.foreground;
        if fg.pid != me || fg.hwnd == 0 {
            return None;
        }
        let child = k.scripts.keys().copied().find(|&pid| pid != me && k.running(pid) && crate::win32::foreground::descends(k, pid, me))?;
        k.scripts.remove(&child)
    });
    let Some(script) = script else {
        return false;
    };
    if trace() || std::env::var_os("OTW_TRACE_INPUT").is_some() {
        eprintln!("[process] {me:#x}, whose window is the foreground one, takes back the input it lent: {:?}", script.commands);
    }
    let mut shared = ctx.shared.borrow_mut();
    shared.gui.script_lent = false;
    take_back(&mut shared, script);
    true
}

fn reclaim(state: &RefCell<SharedState>) -> bool {
    let (pid, lent) = {
        let shared = state.borrow();
        (shared.pid, shared.gui.script_lent)
    };
    if !lent {
        // A process that has the script may still be given more of it (a
        // family member it handed the script to ended, or handed it back).
        if HANDED_OVER.load(std::sync::atomic::Ordering::SeqCst) {
            if let Some(script) = kobj::with(|k| k.scripts.remove(&pid)) {
                take_back(&mut state.borrow_mut(), script);
            }
        }
        return true;
    }
    let Some(script) = kobj::with(|k| k.scripts.remove(&pid)) else {
        return false;
    };
    let mut shared = state.borrow_mut();
    shared.gui.script_lent = false;
    take_back(&mut shared, script);
    true
}

/// Put `script`, given back, before what this process has (what it was
/// given meanwhile, by another child, comes after). An empty one (from a
/// process that had handed its script on) leaves the wait under way, and
/// leaves a process that has not read its script yet to read `OTW_INPUT`
/// (#383: the headless runner's next first program, process 1 again, took
/// the empty one the last run's programs gave back as its whole script).
fn take_back(shared: &mut SharedState, script: Script) {
    if !script.has_input() {
        return;
    }
    let commands = shared.gui.script.get_or_insert_with(VecDeque::new);
    let later = std::mem::take(commands);
    commands.extend(script.commands);
    commands.extend(later);
    shared.gui.script_wait = script.wait;
    shared.gui.script_until = script.until;
}

/// A minimal Windows program whose entry point jumps to the subsystem
/// function `KERNEL32!function` (which never returns): Windows' own small
/// programs, such as RUNDLL32.EXE, that OTW carries out itself.
pub fn stub_program(function: &str) -> Vec<u8> {
    stub_program_for(function, 2)
}

/// Windows' own small programs that OTW carries out itself, by file name:
/// RUNDLL32.EXE, MSIEXEC.EXE, the console host and the command interpreter.
pub fn builtin_program(file: &str) -> Option<Vec<u8>> {
    match file.to_ascii_uppercase().as_str() {
        "RUNDLL32.EXE" => Some(stub_program("OTW_RunDll32")),
        // Windows Installer's (`msi::msiexec`).
        "MSIEXEC.EXE" => Some(stub_program("OTW_MsiExec")),
        "CONHOST.EXE" => Some(stub_program("OTW_ConHost")),
        // A console program.
        "CMD.EXE" => Some(stub_program_for("OTW_Cmd", 3)),
        // COM servers' registration (`regsvr32`); 64-bit for a 64-bit DLL
        // (`builtin_program_for`).
        "REGSVR32.EXE" => Some(stub_program("OTW_RegSvr32")),
        // The service control manager's command line (`services::sc`).
        "SC.EXE" => Some(stub_program_for("OTW_Sc", 3)),
        // Network settings from the command line: its DNS-over-HTTPS
        // commands (`netcfg::doh::netsh`, #526).
        "NETSH.EXE" => Some(stub_program_for("OTW_Netsh", 3)),
        // The service control manager at boot: the automatic services
        // started (`services::boot`); no console, no window.
        "SERVICES.EXE" => Some(stub_program("OTW_Services")),
        _ => None,
    }
}

/// [`builtin_program`] at `path` for the command line it is started with:
/// REGSVR32.EXE is as wide as the DLL it registers (Windows' 32-bit
/// regsvr32 hands a 64-bit DLL to the 64-bit one), found from `directory`
/// when its path is relative. One in SysWOW64 is the 32-bit kind a 32-bit
/// program under WOW64 starts through its file system redirector (#511):
/// a WOW64 process itself, with the redirector and the 32-bit registry
/// view ([`as_wow64_program`]). Elsewhere (`SYSTEM`, OTW's 64-bit system
/// folder, which `System32` is with the redirector off and `Sysnative`
/// always) CMD.EXE, RUNDLL32.EXE and MSIEXEC.EXE are the x86-64 kind when
/// a program for Windows NT starts them (`by_nt`: a 64-bit one, or a
/// 32-bit one past its redirector), as 64-bit Windows' System32 has them
/// (#535); started by a Windows 95 program (or the shell) they are the
/// 32-bit kind told Windows 95.
pub fn builtin_program_for(path: &[u8], command_line: &[u8], directory: &[u8], by_nt: bool) -> Option<Vec<u8>> {
    let file = String::from_utf8_lossy(path.rsplit(|&b| b == b'\\').next().unwrap_or(path)).into_owned();
    let program = builtin_program(&file)?;
    if builtin_is64(path, command_line, directory, by_nt) {
        let (function, subsystem) = X64_BUILTINS.iter().find(|(name, ..)| name.eq_ignore_ascii_case(&file)).map_or(("OTW_RegSvr32", 2), |&(_, function, subsystem)| (function, subsystem));
        if trace() {
            eprintln!("[process] {} runs as the 64-bit {file}", String::from_utf8_lossy(path));
        }
        return Some(stub_program_x64_for(function, subsystem));
    }
    // SysWOW64's; or System32's 64-bit program handing a 32-bit DLL or
    // package to SysWOW64's, as Windows' rundll32 and msiexec do; or one
    // given a 32-bit DLL built for Windows NT (#689).
    let narrow = by_nt && X64_BUILTINS.iter().any(|(name, ..)| name.eq_ignore_ascii_case(&file));
    if in_syswow64(path) || narrow || loads_dll_for_nt(&file, command_line, directory) {
        return Some(as_wow64_program(program));
    }
    Some(program)
}

/// Whether built-in program `file` (RUNDLL32.EXE, REGSVR32.EXE) started
/// with `command_line` loads a 32-bit DLL built for Windows NT
/// (`unicode::needs_nt`) (#689). The 32-bit kind OTW starts for a Windows
/// 95 program (or the shell) has no Windows version of its own: it would
/// run as a Windows 95 program, one registry view, Windows 95's
/// environment and command interpreter, and an NT DLL's registrations
/// (its CLSIDs, #681) would land in the 64-bit view. On Windows such a
/// DLL is only ever run by NT's rundll32 and regsvr32, under WOW64.
fn loads_dll_for_nt(file: &str, command_line: &[u8], directory: &[u8]) -> bool {
    let line = String::from_utf8_lossy(command_line).into_owned();
    let dlls = if file.eq_ignore_ascii_case("RUNDLL32.EXE") {
        rundll32_dll(&line).into_iter().collect()
    } else if file.eq_ignore_ascii_case("REGSVR32.EXE") {
        crate::win32::regsvr32::dlls_named(&line)
    } else {
        return false;
    };
    dlls.iter().any(|dll| {
        dll_file(dll, directory)
            .filter(|bytes| headers_are_64bit(bytes) == Some(false))
            .and_then(|bytes| crate::kernel::pe::PeImage::parse(bytes).ok())
            .is_some_and(|image| crate::win32::unicode::needs_nt(&image))
    })
}

/// The built-in programs that 64-bit Windows' System32 has as 64-bit
/// programs, for a caller for Windows NT (#535): file name, the function
/// their stub runs, subsystem.
const X64_BUILTINS: [(&str, &str, u16); 3] = [("CMD.EXE", "OTW_Cmd", 3), ("RUNDLL32.EXE", "OTW_RunDll32", 2), ("MSIEXEC.EXE", "OTW_MsiExec", 2)];

/// Whether `path` names a file in SysWOW64 itself (not further down).
pub fn in_syswow64(path: &[u8]) -> bool {
    let folder = crate::win32::crt::SYSWOW64.as_bytes();
    path.len() > folder.len() + 1
        && path[..folder.len()].eq_ignore_ascii_case(folder)
        && path[folder.len()] == b'\\'
        && !path[folder.len() + 1..].iter().any(|&b| b == b'\\' || b == b'/')
}

/// A 32-bit built-in program as a program for Windows NT (subsystem
/// version 6.0, `unicode::needs_nt`): under WOW64, so its `System32` is
/// SysWOW64 and it reads the 32-bit registry view, as the programs in
/// 64-bit Windows' SysWOW64 do. Other images (ARM64, x86-64) as they are.
pub fn as_wow64_program(mut file: Vec<u8>) -> Vec<u8> {
    if file.get(0x44..0x46) == Some(0x14Cu16.to_le_bytes().as_slice()) && file.len() >= 0x58 + 50 {
        // The optional header's operating system and subsystem versions.
        let o = 0x58;
        file[o + 40..o + 42].copy_from_slice(&6u16.to_le_bytes());
        file[o + 48..o + 50].copy_from_slice(&6u16.to_le_bytes());
    }
    file
}

/// Whether the built-in program at `path` started with `command_line`
/// runs as a 64-bit process (x86-64 only: on ARM64 the built-in programs
/// are ARM64 ones): REGSVR32.EXE for a 64-bit DLL; CMD.EXE, RUNDLL32.EXE
/// and MSIEXEC.EXE outside SysWOW64 for a caller for Windows NT (`by_nt`),
/// rundll32 unless its DLL is a 32-bit one, msiexec unless its package is
/// (the leaf that runs it reads it: `Dll::builtin_is64`), as 64-bit
/// Windows' System32 programs hand those to SysWOW64's.
pub fn builtin_is64(path: &[u8], command_line: &[u8], directory: &[u8], by_nt: bool) -> bool {
    if cfg!(all(not(feature = "std"), target_arch = "aarch64")) {
        return false;
    }
    let file = String::from_utf8_lossy(path.rsplit(|&b| b == b'\\' || b == b'/').next().unwrap_or(path)).into_owned();
    if X64_BUILTINS.iter().any(|(name, ..)| name.eq_ignore_ascii_case(&file)) {
        if in_syswow64(path) {
            return false;
        }
        // Windows Installer's custom action server for a 64-bit DLL,
        // whoever installs (#660): System32's, a 64-bit process.
        if file.eq_ignore_ascii_case("MSIEXEC.EXE") && is_custom_action_server(command_line) {
            return true;
        }
        if !by_nt {
            return false;
        }
        if file.eq_ignore_ascii_case("RUNDLL32.EXE") {
            let line = String::from_utf8_lossy(command_line).into_owned();
            return rundll32_dll(&line).and_then(|dll| dll_is64(&dll, directory)) != Some(false);
        }
        return crate::win32::dlls::registry::builtin_is64(&file, command_line, directory) != Some(false);
    }
    if !file.eq_ignore_ascii_case("REGSVR32.EXE") {
        return false;
    }
    let line = String::from_utf8_lossy(command_line).into_owned();
    crate::win32::regsvr32::dlls_named(&line).iter().any(|dll| dll_is64(dll, directory) == Some(true))
}

/// Whether msiexec's `command_line` (its program name first) starts it
/// as Windows Installer's custom action server, `msiexec -Embedding ...`
/// (`msi::server`, #660).
pub fn is_custom_action_server(command_line: &[u8]) -> bool {
    let line = String::from_utf8_lossy(command_line).into_owned();
    let line = line.trim_start();
    let rest = match line.strip_prefix('"') {
        Some(quoted) => quoted.split_once('"').map_or("", |(_, rest)| rest),
        None => line.split_once(char::is_whitespace).map_or("", |(_, rest)| rest),
    };
    rest.split_whitespace().next().is_some_and(|word| word.eq_ignore_ascii_case("-Embedding"))
}

/// Whether the DLL `dll` (a path relative to `directory`, or a bare name
/// in the system folder) is a 64-bit one; `None` when it is not found.
fn dll_is64(dll: &str, directory: &[u8]) -> Option<bool> {
    dll_file(dll, directory).and_then(|bytes| headers_are_64bit(&bytes))
}

/// The file of the DLL `dll` (a path relative to `directory`, or a bare
/// name in the system folder); `None` when it is not found.
fn dll_file(dll: &str, directory: &[u8]) -> Option<Vec<u8>> {
    // (OTW's paths are UTF-8, #706.)
    let name = dll.as_bytes().to_vec();
    let guest = crate::win32::crt::absolute_in(directory, &name);
    let found = crate::win32::crt::host_path(&guest).filter(|host| host.is_file()).or_else(|| {
        // A bare name: the system folder.
        let system = [b"C:\\WINDOWS\\SYSTEM\\".as_slice(), &name].concat();
        crate::win32::crt::host_path(&system).filter(|host| host.is_file())
    })?;
    std::fs::read(found).ok()
}

/// The DLL a rundll32 command line (`rundll32 "C:\x.dll",Entry args`, its
/// program first) names.
fn rundll32_dll(line: &str) -> Option<String> {
    let line = line.trim_start();
    let rest = match line.strip_prefix('"') {
        Some(quoted) => quoted.split_once('"')?.1,
        None => line.split_once(char::is_whitespace)?.1,
    };
    let dll = rest.trim_start().split(',').next()?.trim().trim_matches('"');
    (!dll.is_empty()).then(|| dll.to_string())
}

/// [`stub_program_for`] as a 64-bit x86-64 (PE32+) image whose entry
/// jumps through the IAT slot at `BASE + 0x1050` (`jmp [rip+0x4A]`).
pub fn stub_program_x64_for(function: &str, subsystem: u16) -> Vec<u8> {
    let mut file = stub_program_arm64_for(function, subsystem);
    // The same layout; an AMD64 machine and its jump.
    file[0x44..0x46].copy_from_slice(&0x8664u16.to_le_bytes());
    file[0x200..0x208].copy_from_slice(&[0xFF, 0x25, 0x4A, 0x00, 0x00, 0x00, 0xCC, 0xCC]);
    file
}

/// [`stub_program`] as a 64-bit ARM64 (`0xAA64` PE32+) image whose entry
/// loads the 64-bit IAT slot at `BASE + 0x1050` into `X16` and branches to it.
pub fn stub_program_arm64_for(function: &str, subsystem: u16) -> Vec<u8> {
    let mut file = vec![0u8; 0x400];
    let put = |file: &mut Vec<u8>, at: usize, bytes: &[u8]| file[at..at + bytes.len()].copy_from_slice(bytes);
    let put64 = |file: &mut Vec<u8>, at: usize, value: u64| file[at..at + 8].copy_from_slice(&value.to_le_bytes());
    let put32 = |file: &mut Vec<u8>, at: usize, value: u32| file[at..at + 4].copy_from_slice(&value.to_le_bytes());
    let put16 = |file: &mut Vec<u8>, at: usize, value: u16| file[at..at + 2].copy_from_slice(&value.to_le_bytes());
    const BASE: u64 = 0x0040_0000;
    put(&mut file, 0, b"MZ");
    put32(&mut file, 0x3C, 0x40);
    put(&mut file, 0x40, b"PE\0\0");
    // COFF: ARM64 (0xAA64), one section, PE32+ optional header (0xF0), executable + large-address-aware.
    put16(&mut file, 0x44, 0xAA64);
    put16(&mut file, 0x46, 1);
    put16(&mut file, 0x54, 0xF0);
    put16(&mut file, 0x56, 0x0022);
    // Optional header (PE32+ = 0x20B).
    let o = 0x58;
    put16(&mut file, o, 0x020B);
    put32(&mut file, o + 16, 0x1000); // entry point
    put32(&mut file, o + 20, 0x1000); // base of code
    put64(&mut file, o + 24, BASE);   // 64-bit image base
    put32(&mut file, o + 32, 0x1000); // section alignment
    put32(&mut file, o + 36, 0x200);  // file alignment
    put16(&mut file, o + 40, 10);
    put16(&mut file, o + 48, 10);
    put32(&mut file, o + 56, 0x2000); // size of image
    put32(&mut file, o + 60, 0x200);  // size of headers
    put16(&mut file, o + 68, subsystem);
    put16(&mut file, o + 70, 0x0100); // NX_COMPAT
    put64(&mut file, o + 72, 0x10_0000);
    put64(&mut file, o + 80, 0x1000);
    put64(&mut file, o + 88, 0x10_0000);
    put64(&mut file, o + 96, 0x1000);
    put32(&mut file, o + 108, 16);
    put32(&mut file, o + 112 + 8, 0x1010); // import directory RVA
    put32(&mut file, o + 112 + 12, 40);    // import directory size
    // The one section.
    let section = o + 0xF0;
    put(&mut file, section, b".text\0\0\0");
    put32(&mut file, section + 8, 0x1000);
    put32(&mut file, section + 12, 0x1000);
    put32(&mut file, section + 16, 0x200);
    put32(&mut file, section + 20, 0x200);
    put32(&mut file, section + 36, 0xE000_0060);
    // Code at RVA 0x1000: ldr x16, #0x50 (RVA 0x1050); br x16.
    let text = 0x200;
    put32(&mut file, text, 0x5800_0290);
    put32(&mut file, text + 4, 0xD61F_0200);
    put32(&mut file, text + 0x10, 0x1040); // original first thunk
    put32(&mut file, text + 0x10 + 12, 0x1080); // DLL name
    put32(&mut file, text + 0x10 + 16, 0x1050); // first thunk (IAT)
    put64(&mut file, text + 0x40, 0x1060);
    put64(&mut file, text + 0x50, 0x1060);
    put(&mut file, text + 0x62, function.as_bytes());
    put(&mut file, text + 0x80, b"KERNEL32.dll");
    file
}

/// [`stub_program`] for a subsystem: 2 a window program, 3 a console one.
pub fn stub_program_for(function: &str, subsystem: u16) -> Vec<u8> {
    #[cfg(all(not(feature = "std"), target_arch = "aarch64"))]
    {
        return stub_program_arm64_for(function, subsystem);
    }
    #[cfg(not(all(not(feature = "std"), target_arch = "aarch64")))]
    {
    let mut file = vec![0u8; 0x400];
    let put = |file: &mut Vec<u8>, at: usize, bytes: &[u8]| file[at..at + bytes.len()].copy_from_slice(bytes);
    let put32 = |file: &mut Vec<u8>, at: usize, value: u32| file[at..at + 4].copy_from_slice(&value.to_le_bytes());
    let put16 = |file: &mut Vec<u8>, at: usize, value: u16| file[at..at + 2].copy_from_slice(&value.to_le_bytes());
    const BASE: u32 = 0x0040_0000;
    put(&mut file, 0, b"MZ");
    put32(&mut file, 0x3C, 0x40);
    put(&mut file, 0x40, b"PE\0\0");
    // COFF: i386, one section, optional header size, executable 32-bit.
    put16(&mut file, 0x44, 0x14C);
    put16(&mut file, 0x46, 1);
    put16(&mut file, 0x54, 0xE0);
    put16(&mut file, 0x56, 0x0102);
    // Optional header.
    let o = 0x58;
    put16(&mut file, o, 0x10B);
    put32(&mut file, o + 16, 0x1000); // entry point
    put32(&mut file, o + 20, 0x1000);
    put32(&mut file, o + 28, BASE);
    put32(&mut file, o + 32, 0x1000); // section alignment
    put32(&mut file, o + 36, 0x200); // file alignment
    put16(&mut file, o + 40, 4);
    put16(&mut file, o + 48, 4);
    put32(&mut file, o + 56, 0x2000); // size of image
    put32(&mut file, o + 60, 0x200); // size of headers
    put16(&mut file, o + 68, subsystem);
    put32(&mut file, o + 72, 0x10_0000);
    put32(&mut file, o + 76, 0x1000);
    put32(&mut file, o + 80, 0x10_0000);
    put32(&mut file, o + 84, 0x1000);
    put32(&mut file, o + 92, 16);
    put32(&mut file, o + 96 + 8, 0x1010); // import directory
    put32(&mut file, o + 96 + 12, 40);
    // The one section.
    let section = o + 0xE0;
    put(&mut file, section, b".text\0\0\0");
    put32(&mut file, section + 8, 0x1000);
    put32(&mut file, section + 12, 0x1000);
    put32(&mut file, section + 16, 0x200);
    put32(&mut file, section + 20, 0x200);
    put32(&mut file, section + 36, 0xE000_0060);
    // Code: jmp [IAT]; imports of KERNEL32!function.
    let text = 0x200;
    put(&mut file, text, &[0xFF, 0x25]);
    put32(&mut file, text + 2, BASE + 0x1050);
    put32(&mut file, text + 0x10, 0x1040); // original first thunk
    put32(&mut file, text + 0x10 + 12, 0x1080); // DLL name
    put32(&mut file, text + 0x10 + 16, 0x1050); // first thunk
    put32(&mut file, text + 0x40, 0x1060);
    put32(&mut file, text + 0x50, 0x1060);
    put(&mut file, text + 0x62, function.as_bytes());
    put(&mut file, text + 0x80, b"KERNEL32.dll");
    file
    }
}

#[cfg(test)]
#[path = "spawn_std_tests.rs"]
mod std_tests;

#[cfg(test)]
#[path = "handle_none_tests.rs"]
mod handle_none_tests;

#[cfg(test)]
#[path = "std_close_tests.rs"]
mod std_close_tests;

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

    /// A leaf's state (kept by type in `SharedState::ext`) that says when
    /// it is dropped, and holds some memory.
    struct Leaf {
        bytes: Vec<u8>,
        dropped: Option<std::sync::Arc<AtomicU32>>,
    }

    impl Default for Leaf {
        fn default() -> Self {
            Leaf { bytes: Vec::new(), dropped: None }
        }
    }

    impl Drop for Leaf {
        fn drop(&mut self) {
            if let Some(dropped) = &self.dropped {
                dropped.fetch_add(1, Ordering::SeqCst);
            }
        }
    }

    /// A process's state holding 1 MiB in a leaf's state and 64 KiB of
    /// its own; the leaf's drops are counted.
    fn busy_state() -> (Rc<RefCell<SharedState>>, std::sync::Arc<AtomicU32>) {
        // A state's drop ends its test process; the kernel's tables it
        // touches then are set up first by one ended here, not in the
        // count of what freeing a state frees (#1215).
        drop(SharedState::default());
        let dropped = std::sync::Arc::new(AtomicU32::new(0));
        let shared = Rc::new(RefCell::new(SharedState::default()));
        {
            let mut state = shared.borrow_mut();
            *state.ext.get_mut::<Leaf>() = Leaf { bytes: vec![7; 1 << 20], dropped: Some(dropped.clone()) };
            state.section_bytes.insert(4, vec![1; 64 << 10]);
        }
        (shared, dropped)
    }

    /// What a process's first thread owns on its stack (the bare-metal
    /// kernel's runner: the state, and the loaded program's own handle).
    struct Owner {
        _state: Rc<RefCell<SharedState>>,
        _program: Rc<RefCell<SharedState>>,
        _calls: Vec<u64>,
    }

    #[test]
    fn a_given_up_processs_state_goes_with_its_runner() {
        // #370: the runner lives on a stack that is never unwound; the
        // thread that frees the process drops it in its place, and the
        // state goes with the last handle, its leaves' states with it.
        let (shared, dropped) = busy_state();
        assert_eq!(shared.borrow().ext.len(), 1);
        let state = Rc::downgrade(&shared);
        let mut stack = std::mem::ManuallyDrop::new(Owner { _program: shared.clone(), _state: shared, _calls: vec![0; 1024] });
        let ((), freed) = crate::platform::sized::TestHeap::net(|| unsafe { std::mem::ManuallyDrop::drop(&mut stack) });
        assert_eq!(state.strong_count(), 0, "the runner held the last handles");
        assert_eq!(dropped.load(Ordering::SeqCst), 1);
        assert!(freed <= -((1 << 20) + (64 << 10) + 8 * 1024), "freed {freed} bytes");
        // Nothing left to empty, and nothing dropped twice.
        assert_eq!(unsafe { free_left(&state) }, Left::Freed);
        assert_eq!(dropped.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_handle_left_on_a_stopped_threads_stack_still_lets_the_state_go() {
        // A thread given up in the middle of a service keeps a handle and
        // a borrow on its stack, never given back: the state is emptied
        // in its place, past the borrow.
        let (shared, dropped) = busy_state();
        let state = Rc::downgrade(&shared);
        let stopped: &'static Rc<RefCell<SharedState>> = Box::leak(Box::new(shared.clone()));
        std::mem::forget(stopped.borrow_mut());
        let stack = Owner { _program: shared.clone(), _state: shared, _calls: Vec::new() };
        drop(stack);
        assert_eq!(state.strong_count(), 1);
        assert_eq!(dropped.load(Ordering::SeqCst), 0, "still held");
        // The state put in its place is made outside the count (#1215):
        // in unit tests a new state is a new test process, entered in the
        // kernel's tables of processes, one for every test of the run and
        // never shrinking, which then and again grow (all at once) on
        // this thread.
        let empty = SharedState::default();
        let (left, freed) = crate::platform::sized::TestHeap::net(|| unsafe { free_left_into(&state, || empty) });
        assert_eq!(left, Left::Emptied { holders: 1 });
        assert_eq!(dropped.load(Ordering::SeqCst), 1);
        assert!(freed <= -((1 << 20) + (64 << 10)), "freed {freed} bytes");
        // What stays: a new state, empty (its leaves' states not made).
        let kept = state.upgrade().unwrap();
        let kept = unsafe { &*kept.as_ptr() };
        assert_eq!(kept.ext.len(), 0);
        assert!(kept.section_bytes.is_empty());
    }

    #[test]
    fn a_programs_bitness_comes_from_its_headers() {
        let mut image = vec![0u8; 0x200];
        image[..2].copy_from_slice(b"MZ");
        image[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        image[0x80..0x84].copy_from_slice(b"PE\0\0");
        image[0x98..0x9A].copy_from_slice(&0x10Bu16.to_le_bytes());
        assert_eq!(headers_are_64bit(&image), Some(false));
        image[0x98..0x9A].copy_from_slice(&0x20Bu16.to_le_bytes());
        assert_eq!(headers_are_64bit(&image), Some(true));
        assert_eq!(headers_are_64bit(b"MZ OTW: msiexec runs built in\\r\\n"), None);
        assert_eq!(headers_are_64bit(&image[..0x90]), None, "cut short");
        assert_eq!(headers_are_64bit(b"#!/bin/sh"), None);
    }

    /// The headers of a program for `machine`, PE32+ when `is64`.
    fn headers_for(machine: u16, is64: bool) -> Vec<u8> {
        let mut image = vec![0u8; 0x200];
        image[..2].copy_from_slice(b"MZ");
        image[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        image[0x80..0x84].copy_from_slice(b"PE\0\0");
        image[0x84..0x86].copy_from_slice(&machine.to_le_bytes());
        image[0x98..0x9A].copy_from_slice(&if is64 { 0x20Bu16 } else { 0x10B }.to_le_bytes());
        image
    }

    /// OTW on ARM64 runs ARM64 programs only, on x64 all but ARM64 ones
    /// (#1315), as each kernel's loader (`ArchProcess::supports_image`).
    #[test]
    fn a_program_for_another_processor_is_told_apart() {
        let x86 = headers_for(0x14C, false);
        let x64 = headers_for(0x8664, true);
        let arm64 = headers_for(0xAA64, true);
        assert_eq!(pe_machine(&x64), Some(0x8664));
        assert_eq!(pe_machine(b"MZ OTW: msiexec runs built in"), None);
        assert_eq!(other_machine(&x86, Cpu::Arm64), Some(0x14C));
        assert_eq!(other_machine(&x64, Cpu::Arm64), Some(0x8664));
        assert_eq!(other_machine(&arm64, Cpu::Arm64), None);
        assert_eq!(other_machine(&x86, Cpu::X64), None);
        assert_eq!(other_machine(&x64, Cpu::X64), None);
        assert_eq!(other_machine(&arm64, Cpu::X64), Some(0xAA64));
        // An ARM64 machine in a PE32 is no ARM64 program either.
        assert_eq!(other_machine(&headers_for(0xAA64, false), Cpu::Arm64), Some(0xAA64));
        // No PE program: starting it fails its own way.
        assert_eq!(other_machine(b"#!/bin/sh", Cpu::Arm64), None);
        assert_eq!(other_machine(&x64[..0x84], Cpu::Arm64), None, "cut short");
        assert_eq!([0x14C, 0x8664, 0xAA64, 0x1C4].map(machine_name), ["x86", "x64", "ARM64", "ARM"]);
        // Hosted, the runner takes any program.
        assert_eq!(THIS_CPU, None);
        assert_eq!(refuse_other_machine(b"C:\\nowhere\\setup.exe"), Ok(()));
    }

    #[test]
    fn the_shell_names_the_program_and_its_processor() {
        let (title, text) = other_machine_notice("npp.8.9.Installer.x64.exe", 0x8664, Cpu::Arm64);
        assert_eq!(title, "npp.8.9.Installer.x64.exe");
        assert!(text.starts_with("npp.8.9.Installer.x64.exe can't run on this computer. It is made for x64 processors, and this computer has an ARM64 processor."), "{text}");
        assert!(text.contains("does not run x86 or x64 programs yet"), "{text}");
        let (_, text) = other_machine_notice("tool.exe", 0xAA64, Cpu::X64);
        assert!(text.contains("made for ARM64 processors, and this computer has an x64 processor"), "{text}");
        assert!(!text.contains("yet"), "{text}");
        let error = other_machine_error(b"C:\\dl\\setup.exe", 0x14C, Cpu::Arm64);
        assert!(error.starts_with("C:\\dl\\setup.exe is not a valid Win32 application"), "{error}");
        assert!(error.contains("made for x86 processors"), "{error}");
    }

    #[test]
    fn arm64_stub_program_parses_and_imports_kernel32_entry() {
        let bytes = stub_program_arm64_for("OTW_ConHost", 2);
        assert_eq!(headers_are_64bit(&bytes), Some(true));
        let pe = crate::kernel::pe::PeImage::parse(bytes).expect("valid ARM64 PE32+");
        assert!(pe.is_arm64());
        assert_eq!(pe.machine, 0xAA64);
        assert_eq!(pe.subsystem(), 2);
        assert_eq!(pe.entry_rva, 0x1000);
        assert_eq!(pe.imports.len(), 1);
        assert_eq!(pe.imports[0].dll, "KERNEL32.dll");
        assert_eq!(pe.imports[0].first_thunk_rva, 0x1050);
        assert_eq!(pe.imports[0].names.len(), 1);
        assert_eq!(pe.imports[0].names[0].as_str(), Some("OTW_ConHost"));
    }

    use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
    use crate::win32::{nt6::testing::Sparse, GuestMemory, Launcher, LauncherSlot};

    const STILL_ACTIVE: u32 = 259;
    const WAIT_TIMEOUT: u32 = 258;
    const INFINITE: u32 = u32::MAX;
    const ERROR_BROKEN_PIPE: u32 = 109;
    /// Where the tests' calls keep their strings and structures.
    const COMMAND: u32 = 0x1000;
    const STARTUP: u32 = 0x1100;
    const INFO: u32 = 0x1200;
    const OUT: u32 = 0x1300;
    const BUFFER: u32 = 0x2000;

    /// A program the tests start: Rust code standing in for one, with its
    /// own process's context and memory.
    type Program = fn(&ApiContext, &mut Sparse) -> u32;

    thread_local! {
        /// What the last CreateProcess on this thread told the launcher of
        /// the program's bitness (`LaunchOptions::image64`).
        static IMAGE64: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    }

    /// Starts every program as `.0`, alongside its parent on a host thread
    /// (as `vm::NestedLauncher` does a VM), through `spawn`.
    struct Programs(Program);

    impl Launcher for Programs {
        fn start(&self, parent: &ApiContext, path: &[u8], command_line: &[u8], directory: &[u8], options: LaunchOptions) -> Result<u32, String> {
            IMAGE64.with(|i| i.set(options.image64));
            let mut child = prepare(parent, path, command_line, directory, options, false);
            let pid = child.pid;
            let program = self.0;
            std::thread::spawn(move || {
                let ctx = ApiContext { shared: child.state(), ..ApiContext::default() };
                while suspended(pid) {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                let code = program(&ctx, &mut Sparse::new(4));
                ended(&ctx.shared, code);
            });
            Ok(pid)
        }
    }

    /// A 32-bit KERNEL32 call, as a program makes it.
    fn call(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
        let args = Args::new(args.iter().map(|&a| u64::from(a)).collect(), false);
        SystemCalls::call(ctx, memory, "KERNEL32.dll", &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}")).value
    }

    /// A 32-bit process of its own (a parent), that starts programs as
    /// `program`, on a drive with `C:\CHILD.EXE`.
    fn parent(program: Program) -> (ApiContext, Sparse) {
        let root = crate::win32::crt::TestDir::drive(&format!("spawn-{:?}", std::thread::current().id())).kept();
        std::fs::write(root.join("CHILD.EXE"), b"MZ").unwrap();
        let ctx = ApiContext::default();
        let pid = kobj::with(|k| k.new_pid(0, false));
        let launcher: Rc<dyn Launcher> = Rc::new(Programs(program));
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.pid = pid;
            shared.launcher = LauncherSlot(Some(launcher));
        }
        (ctx, Sparse::new(4))
    }

    /// CreateProcessA("C:\CHILD.EXE", inherit, flags, STARTUPINFO with
    /// `std_handles` when given): its process and thread handles.
    fn create_process(ctx: &ApiContext, memory: &mut Sparse, inherit: bool, flags: u32, std_handles: Option<[u32; 3]>) -> (u32, u32) {
        let _ = memory.write_bytes(COMMAND, b"C:\\CHILD.EXE\0");
        let _ = memory.write_bytes(STARTUP, &[0; 68]);
        let _ = memory.write_u32(STARTUP, 68);
        if let Some(handles) = std_handles {
            let _ = memory.write_u32(STARTUP + 44, 0x100);
            for (index, handle) in handles.iter().enumerate() {
                let _ = memory.write_u32(STARTUP + 56 + 4 * index as u32, *handle);
            }
        }
        let made = call(ctx, memory, "CreateProcessA", &[0, COMMAND, 0, 0, u32::from(inherit), flags, 0, 0, STARTUP, INFO]);
        assert_eq!(made, 1, "CreateProcess succeeds");
        let info = memory.read_bytes(INFO, 8).unwrap();
        (u32::from_le_bytes(info[0..4].try_into().unwrap()), u32::from_le_bytes(info[4..8].try_into().unwrap()))
    }

    fn exit_code(ctx: &ApiContext, memory: &mut Sparse, name: &str, handle: u32) -> u32 {
        assert_eq!(call(ctx, memory, name, &[handle, OUT]), 1);
        memory.read_u32(OUT).unwrap()
    }

    /// An inheritable anonymous pipe: (read end, write end).
    fn pipe(ctx: &ApiContext, memory: &mut Sparse) -> (u32, u32) {
        // SECURITY_ATTRIBUTES: length, descriptor, bInheritHandle.
        let _ = memory.write_bytes(OUT + 8, &[12, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0]);
        assert_eq!(call(ctx, memory, "CreatePipe", &[OUT, OUT + 4, OUT + 8, 0]), 1);
        (memory.read_u32(OUT).unwrap(), memory.read_u32(OUT + 4).unwrap())
    }

    /// Read a pipe until it breaks (its writers are gone).
    fn read_all(ctx: &ApiContext, memory: &mut Sparse, handle: u32) -> Vec<u8> {
        let mut all = Vec::new();
        while call(ctx, memory, "ReadFile", &[handle, BUFFER, 64, OUT, 0]) == 1 {
            let read = memory.read_u32(OUT).unwrap() as usize;
            all.extend(memory.read_bytes(BUFFER, read).unwrap());
        }
        assert_eq!(ctx.shared.borrow().last_error, ERROR_BROKEN_PIPE);
        all
    }

    fn write(ctx: &ApiContext, memory: &mut Sparse, handle: u32, text: &[u8]) -> u32 {
        let _ = memory.write_bytes(BUFFER, text);
        call(ctx, memory, "WriteFile", &[handle, BUFFER, text.len() as u32, OUT, 0])
    }

    #[test]
    fn a_child_that_inherits_has_its_parents_open_files_by_number() {
        let dir = crate::win32::crt::TestDir::new("spawn-files").kept();
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("bundle.exe");
        std::fs::write(&path, b"MZ the bundle").unwrap();
        let parent = ApiContext::default();
        {
            let mut shared = parent.shared.borrow_mut();
            shared.files.insert(0x234, std::fs::File::open(&path).unwrap());
            shared.file_paths.insert(0x234, b"C:\\BUNDLE.EXE".to_vec());
            shared.own_inheritable.insert(0x234);
            // One not marked inheritable stays the parent's (#298).
            shared.files.insert(0x238, std::fs::File::open(&path).unwrap());
            shared.next_handle = 0x240;
        }
        for inherit in [true, false] {
            let options = LaunchOptions { inherit, ..Default::default() };
            let mut child = prepare(&parent, b"C:\\CHILD.EXE", b"CHILD.EXE", b"", options, true);
            let state = child.state();
            let state = state.borrow();
            assert_eq!(state.files.contains_key(&0x234), inherit, "inherit: {inherit}");
            assert!(!state.files.contains_key(&0x238), "not inheritable");
            if inherit {
                assert_eq!(state.file_paths[&0x234], b"C:\\BUNDLE.EXE");
                assert!(state.own_inheritable.contains(&0x234), "inheritable in the child too");
                // Its own next files do not take the inherited numbers.
                assert!(state.next_handle >= 0x240);
            }
        }
        // Listed (PROC_THREAD_ATTRIBUTE_HANDLE_LIST): only those listed.
        let options = LaunchOptions { inherit: true, handles: Some(vec![0x238]), ..Default::default() };
        let mut child = prepare(&parent, b"C:\\CHILD.EXE", b"CHILD.EXE", b"", options, true);
        let state = child.state();
        assert!(state.borrow().files.contains_key(&0x238) && !state.borrow().files.contains_key(&0x234));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn create_process_returns_at_once_and_waiting_on_the_process_waits_for_its_end() {
        static GO: AtomicBool = AtomicBool::new(false);
        fn child(_: &ApiContext, _: &mut Sparse) -> u32 {
            while !GO.load(Ordering::SeqCst) {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            7
        }
        let (ctx, mut memory) = parent(child);
        let (process, thread) = create_process(&ctx, &mut memory, false, 0, None);
        // The child runs (and waits) while the parent goes on.
        assert_eq!(exit_code(&ctx, &mut memory, "GetExitCodeProcess", process), STILL_ACTIVE);
        assert_eq!(exit_code(&ctx, &mut memory, "GetExitCodeThread", thread), STILL_ACTIVE);
        assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[process, 0]), WAIT_TIMEOUT);
        assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[process, 20]), WAIT_TIMEOUT);
        GO.store(true, Ordering::SeqCst);
        assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[process, INFINITE]), 0);
        assert_eq!(exit_code(&ctx, &mut memory, "GetExitCodeProcess", process), 7);
        assert_eq!(exit_code(&ctx, &mut memory, "GetExitCodeThread", thread), 7);
        // WaitForMultipleObjects (all) on both handles is satisfied too.
        let _ = memory.write_bytes(OUT + 16, &[process.to_le_bytes(), thread.to_le_bytes()].concat());
        assert_eq!(call(&ctx, &mut memory, "WaitForMultipleObjects", &[2, OUT + 16, 1, INFINITE]), 0);
    }

    #[test]
    fn a_program_created_suspended_starts_when_its_thread_is_resumed() {
        static RAN: AtomicBool = AtomicBool::new(false);
        fn child(_: &ApiContext, _: &mut Sparse) -> u32 {
            RAN.store(true, Ordering::SeqCst);
            0
        }
        let (ctx, mut memory) = parent(child);
        const CREATE_SUSPENDED: u32 = 4;
        let (process, thread) = create_process(&ctx, &mut memory, false, CREATE_SUSPENDED, None);
        assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[process, 50]), WAIT_TIMEOUT);
        assert!(!RAN.load(Ordering::SeqCst), "a suspended program does not run");
        assert_eq!(exit_code(&ctx, &mut memory, "GetExitCodeProcess", process), STILL_ACTIVE);
        // ResumeThread gives the previous suspend count.
        assert_eq!(call(&ctx, &mut memory, "ResumeThread", &[thread]), 1);
        assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[process, INFINITE]), 0);
        assert!(RAN.load(Ordering::SeqCst));
        assert_eq!(call(&ctx, &mut memory, "ResumeThread", &[thread]), 0);
    }

    #[test]
    fn a_parent_reads_the_output_of_its_running_child_through_a_pipe() {
        // The child writes to its standard output (the pipe's write end,
        // which it inherited); the parent reads the first part while the
        // child still runs, and the rest until the child's end breaks it.
        static FIRST_READ: AtomicBool = AtomicBool::new(false);
        static PIPE_WRITE: AtomicU32 = AtomicU32::new(0);
        fn child(ctx: &ApiContext, memory: &mut Sparse) -> u32 {
            let out = call(ctx, memory, "GetStdHandle", &[(-11i32) as u32]);
            // An inherited handle keeps its number.
            assert_eq!(out, PIPE_WRITE.load(Ordering::SeqCst));
            assert_eq!(write(ctx, memory, out, b"hello "), 1);
            while !FIRST_READ.load(Ordering::SeqCst) {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            assert_eq!(write(ctx, memory, out, b"from the child"), 1);
            0
        }
        let (ctx, mut memory) = parent(child);
        let (read, write_end) = pipe(&ctx, &mut memory);
        PIPE_WRITE.store(write_end, Ordering::SeqCst);
        // The parent's end stays its own.
        assert_eq!(call(&ctx, &mut memory, "SetHandleInformation", &[read, 1, 0]), 1);
        let (process, _) = create_process(&ctx, &mut memory, true, 0, Some([0, write_end, write_end]));
        assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[write_end]), 1);
        assert_eq!(call(&ctx, &mut memory, "ReadFile", &[read, BUFFER, 6, OUT, 0]), 1);
        let read_now = memory.read_u32(OUT).unwrap() as usize;
        assert_eq!(memory.read_bytes(BUFFER, read_now).unwrap(), b"hello ");
        assert_eq!(exit_code(&ctx, &mut memory, "GetExitCodeProcess", process), STILL_ACTIVE);
        FIRST_READ.store(true, Ordering::SeqCst);
        assert_eq!(read_all(&ctx, &mut memory, read), b"from the child");
        assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[process, INFINITE]), 0);
    }

    #[test]
    fn the_program_is_read_without_the_parents_lock_and_its_handles_are_as_before() {
        // Firefox's threads waited ~300 ms for its lock while
        // CreateProcessAsUserW found and read the new program's file (#106).
        static STD_OUT: AtomicU32 = AtomicU32::new(0);
        static OWNS_PIPE: AtomicBool = AtomicBool::new(false);
        static PIPE_WRITE: AtomicU32 = AtomicU32::new(0);
        fn child(ctx: &ApiContext, memory: &mut Sparse) -> u32 {
            STD_OUT.store(call(ctx, memory, "GetStdHandle", &[(-11i32) as u32]), Ordering::SeqCst);
            let pid = ctx.shared.borrow().pid;
            OWNS_PIPE.store(kobj::with(|k| k.owns(pid, PIPE_WRITE.load(Ordering::SeqCst))), Ordering::SeqCst);
            0
        }
        let (ctx, mut memory) = parent(child);
        // A 32-bit program's file.
        let root = crate::win32::crt::TEST_DRIVE.with(|d| d.borrow().clone()).unwrap();
        std::fs::write(root.join("CHILD.EXE"), stub_program_for("OTW_RunDll32", 2)).unwrap();
        let (read, write_end) = pipe(&ctx, &mut memory);
        PIPE_WRITE.store(write_end, Ordering::SeqCst);
        assert_eq!(call(&ctx, &mut memory, "SetHandleInformation", &[read, 1, 0]), 1);
        let (process, thread) = {
            // As the bare-metal kernel runs the call: with the lock.
            let (_hold, _scope) = crate::win32::slow::testing::enter(&ctx, "CreateProcessA");
            let made = create_process(&ctx, &mut memory, true, 0, Some([0, write_end, write_end]));
            assert_eq!(crate::win32::slow::take_released(), [true], "found and read without the lock, once");
            assert!(crate::kernel::lock::holding());
            made
        };
        // What was read went to the launcher: it reads the file no more.
        assert_eq!(IMAGE64.with(std::cell::Cell::get), Some(false));
        // The handles, as before: the process and its thread, the child's
        // id in PROCESS_INFORMATION, the inherited pipe by its number as
        // the child's standard output.
        let pid = memory.read_u32(INFO + 8).unwrap();
        assert_eq!(memory.read_u32(INFO + 12), Some(pid));
        for handle in [process, thread] {
            match ctx.shared.borrow().sync.objects.get(&handle) {
                Some(crate::win32::sync::Object::Process { pid: of, .. }) => assert_eq!(*of, pid),
                other => panic!("{handle:#x}: {other:?}"),
            }
        }
        assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[process, INFINITE]), 0);
        assert_eq!(STD_OUT.load(Ordering::SeqCst), write_end);
        assert!(OWNS_PIPE.load(Ordering::SeqCst));
        assert_eq!(exit_code(&ctx, &mut memory, "GetExitCodeProcess", process), 0);
        // A program that is not there: ERROR_FILE_NOT_FOUND, looked for
        // without the lock too.
        let (_hold, _scope) = crate::win32::slow::testing::enter(&ctx, "CreateProcessA");
        let _ = memory.write_bytes(COMMAND, b"C:\\MISSING.EXE\0");
        assert_eq!(call(&ctx, &mut memory, "CreateProcessA", &[0, COMMAND, 0, 0, 0, 0, 0, 0, STARTUP, INFO]), 0);
        assert_eq!(ctx.shared.borrow().last_error, 2);
        assert_eq!(crate::win32::slow::take_released(), [true]);
    }

    #[test]
    fn a_child_inherits_only_inheritable_handles_and_only_when_asked() {
        static SEEN: [AtomicU32; 3] = [const { AtomicU32::new(0) }; 3];
        static HANDLES: [AtomicU32; 2] = [const { AtomicU32::new(0) }; 2];
        static RUN: AtomicU32 = AtomicU32::new(0);
        fn child(ctx: &ApiContext, _: &mut Sparse) -> u32 {
            let pid = ctx.shared.borrow().pid;
            let owns = |index: usize| u32::from(kobj::with(|k| k.owns(pid, HANDLES[index].load(Ordering::SeqCst))));
            // Bit 0: the inheritable handle; bit 1: the other one.
            SEEN[RUN.load(Ordering::SeqCst) as usize].store(owns(0) | owns(1) << 1, Ordering::SeqCst);
            0
        }
        let (ctx, mut memory) = parent(child);
        let (kept, inheritable) = pipe(&ctx, &mut memory);
        assert_eq!(call(&ctx, &mut memory, "SetHandleInformation", &[kept, 1, 0]), 1);
        HANDLES[0].store(inheritable, Ordering::SeqCst);
        HANDLES[1].store(kept, Ordering::SeqCst);
        for (run, inherit) in [(0, true), (1, false)] {
            RUN.store(run, Ordering::SeqCst);
            let (process, _) = create_process(&ctx, &mut memory, inherit, 0, None);
            assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[process, INFINITE]), 0);
        }
        assert_eq!(SEEN[0].load(Ordering::SeqCst), 1, "bInheritHandles: the inheritable handle only");
        assert_eq!(SEEN[1].load(Ordering::SeqCst), 0, "no bInheritHandles: none");
        // Its end closed the handles it had: the pipe's writer is the
        // parent's alone again.
        assert_eq!(write(&ctx, &mut memory, inheritable, b"x"), 1);
        assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[inheritable]), 1);
        assert_eq!(read_all(&ctx, &mut memory, kept), b"x");
    }

    /// Write SECURITY_ATTRIBUTES (32-bit) with `inherit` at OUT + 8: its
    /// address.
    fn attributes(memory: &mut Sparse, inherit: bool) -> u32 {
        let _ = memory.write_bytes(OUT + 8, &[12, 0, 0, 0, 0, 0, 0, 0, u8::from(inherit), 0, 0, 0]);
        OUT + 8
    }

    #[test]
    fn a_child_inherits_its_parents_inheritable_events_mutexes_and_semaphores_by_number() {
        // #296: an event, mutex or semaphore made inheritable in its
        // Create call (SECURITY_ATTRIBUTES.bInheritHandle), in an Open
        // call or by DuplicateHandle in its own process stayed the
        // parent's own: the child had nothing at its number. One made
        // inheritable with SetHandleInformation (#291) was shared, but the
        // child, seeing a number below kobj's, took it for none.
        const SYNCHRONIZE: u32 = 0x0010_0000;
        const WAIT_ABANDONED: u32 = 0x80;
        static HANDLES: [AtomicU32; 7] = [const { AtomicU32::new(0) }; 7];
        static OWNED: AtomicU32 = AtomicU32::new(0);
        static INHERITABLE: AtomicU32 = AtomicU32::new(0);
        static TAKEN: AtomicU32 = AtomicU32::new(u32::MAX);
        static FAILED: AtomicU32 = AtomicU32::new(0);
        fn child(ctx: &ApiContext, memory: &mut Sparse) -> u32 {
            let pid = ctx.shared.borrow().pid;
            let handle = |index: usize| HANDLES[index].load(Ordering::SeqCst);
            // Bit n: it has handle n; and has it inheritable in turn.
            // (What fails is noted, not asserted here: a panic on this
            // thread would leave the parent waiting for good.)
            let fails = |bit: u32| FAILED.fetch_or(1 << bit, Ordering::SeqCst);
            for index in 0..HANDLES.len() {
                if kobj::with(|k| k.owns(pid, handle(index))) {
                    OWNED.fetch_or(1 << index, Ordering::SeqCst);
                    if call(ctx, memory, "GetHandleInformation", &[handle(index), OUT]) != 1 {
                        fails(index as u32);
                    }
                    if memory.read_u32(OUT) == Some(1) {
                        INHERITABLE.fetch_or(1 << index, Ordering::SeqCst);
                    }
                }
            }
            // What it does with them its parent sees.
            for index in [0, 3, 5] {
                if call(ctx, memory, "SetEvent", &[handle(index)]) != 1 {
                    fails(8 + index as u32);
                }
            }
            if call(ctx, memory, "ReleaseSemaphore", &[handle(2), 1, 0]) != 1 {
                fails(16);
            }
            // It takes the mutex and ends holding it: abandoned.
            TAKEN.store(call(ctx, memory, "WaitForSingleObject", &[handle(1), 0]), Ordering::SeqCst);
            // The named one is free: taken and given back.
            if call(ctx, memory, "WaitForSingleObject", &[handle(4), 0]) != 0 || call(ctx, memory, "ReleaseMutex", &[handle(4)]) != 1 {
                fails(17);
            }
            0
        }
        let (ctx, mut memory) = parent(child);
        let _ = memory.write_bytes(BUFFER, b"otw-296-named\0");
        let sa = attributes(&mut memory, true);
        let made = [
            // 0..2: inheritable in their Create calls.
            call(&ctx, &mut memory, "CreateEventA", &[sa, 1, 0, 0]),
            call(&ctx, &mut memory, "CreateMutexA", &[sa, 0, 0]),
            call(&ctx, &mut memory, "CreateSemaphoreA", &[sa, 0, 2, 0]),
        ];
        // 3: made inheritable afterwards.
        let later = call(&ctx, &mut memory, "CreateEventA", &[0, 1, 0, 0]);
        assert_eq!(call(&ctx, &mut memory, "SetHandleInformation", &[later, 1, 1]), 1);
        // 4: a named mutex, opened inheritable.
        let named = call(&ctx, &mut memory, "CreateMutexA", &[0, 0, BUFFER]);
        let opened = call(&ctx, &mut memory, "OpenMutexA", &[SYNCHRONIZE, 1, BUFFER]);
        // 5: an inheritable duplicate (in its own process) of an event
        // that is not.
        let original = call(&ctx, &mut memory, "CreateEventA", &[0, 1, 0, 0]);
        assert_eq!(call(&ctx, &mut memory, "DuplicateHandle", &[u32::MAX, original, u32::MAX, OUT, 0, 1, 2]), 1);
        let duplicate = memory.read_u32(OUT).unwrap();
        assert_ne!(duplicate, original);
        // 6: not inheritable at all (SECURITY_ATTRIBUTES saying FALSE).
        let sa = attributes(&mut memory, false);
        let kept = call(&ctx, &mut memory, "CreateEventA", &[sa, 1, 0, 0]);
        let handles = [made[0], made[1], made[2], later, opened, duplicate, kept];
        assert!(handles.iter().all(|&h| h != 0) && named != 0);
        for (index, &handle) in handles.iter().enumerate() {
            HANDLES[index].store(handle, Ordering::SeqCst);
            if index != 6 {
                assert_eq!(call(&ctx, &mut memory, "GetHandleInformation", &[handle, OUT]), 1);
                assert_eq!(memory.read_u32(OUT), Some(1), "handle {index} in the parent");
            }
        }
        let (process, _) = create_process(&ctx, &mut memory, true, 0, None);
        assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[process, INFINITE]), 0);
        assert_eq!(OWNED.load(Ordering::SeqCst), 0b011_1111, "all but the one not inheritable, by their numbers");
        assert_eq!(INHERITABLE.load(Ordering::SeqCst), 0b011_1111, "inheritable in the child too");
        assert_eq!(FAILED.load(Ordering::SeqCst), 0, "the child's calls on them");
        assert_eq!(TAKEN.load(Ordering::SeqCst), 0, "the child took the mutex");
        for handle in [made[0], later, duplicate, original] {
            assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[handle, 0]), 0, "{handle:#x}: set by the child");
        }
        assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[made[2], 0]), 0, "released by the child");
        assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[made[2], 0]), WAIT_TIMEOUT, "once");
        assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[made[1], 0]), WAIT_ABANDONED, "the child ended holding it");
        assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[kept, 0]), WAIT_TIMEOUT);
    }

    #[test]
    fn a_64_bit_child_that_inherits_only_events_mutexes_and_semaphores_is_no_helper() {
        // #296: every inheritable event, mutex or semaphore is a kobj
        // handle now; `is_helper` counts channels (a pipe, a section),
        // not signals, as before.
        fn child(_: &ApiContext, _: &mut Sparse) -> u32 {
            0
        }
        let (ctx, mut memory) = parent(child);
        let pid = ctx.shared.borrow().pid;
        let sa = attributes(&mut memory, true);
        let event = call(&ctx, &mut memory, "CreateEventA", &[sa, 1, 0, 0]);
        let mutex = call(&ctx, &mut memory, "CreateMutexA", &[sa, 0, 0]);
        assert_eq!(kobj::with(|k| k.inheritable(pid).len()), 2);
        ctx.shared.borrow_mut().x64 = true;
        let inherit_all = LaunchOptions { inherit: true, ..LaunchOptions::default() };
        let listed = LaunchOptions { inherit: true, handles: Some(vec![event, mutex]), ..LaunchOptions::default() };
        assert!(!is_helper(&ctx, true, &inherit_all));
        assert!(!is_helper(&ctx, true, &listed));
        // A pipe it inherits makes it one (a browser's content process).
        ctx.shared.borrow_mut().x64 = false;
        let (read, _) = pipe(&ctx, &mut memory);
        ctx.shared.borrow_mut().x64 = true;
        assert!(is_helper(&ctx, true, &inherit_all));
        let listed = LaunchOptions { inherit: true, handles: Some(vec![event, read]), ..LaunchOptions::default() };
        assert!(is_helper(&ctx, true, &listed));
        assert!(!is_helper(&ctx, false, &inherit_all), "a 32-bit child never is");
    }

    #[test]
    fn a_child_inherits_only_the_files_its_parent_marked_inheritable() {
        // #298: a child started with bInheritHandles got every file its
        // parent had open, whatever the file's inheritance, and
        // GetHandleInformation said nothing true of a file. On Windows
        // only those marked (SECURITY_ATTRIBUTES, SetHandleInformation,
        // DuplicateHandle's bInheritHandle) reach it.
        static FILES: [AtomicU32; 6] = [const { AtomicU32::new(0) }; 6];
        static OWNED: AtomicU32 = AtomicU32::new(0);
        static INHERITABLE: AtomicU32 = AtomicU32::new(0);
        static READ: AtomicU32 = AtomicU32::new(0);
        fn child(ctx: &ApiContext, memory: &mut Sparse) -> u32 {
            for (index, file) in FILES.iter().enumerate() {
                let handle = file.load(Ordering::SeqCst);
                if ctx.shared.borrow().files.contains_key(&handle) {
                    OWNED.fetch_or(1 << index, Ordering::SeqCst);
                    if call(ctx, memory, "GetHandleInformation", &[handle, OUT]) == 1 && memory.read_u32(OUT) == Some(1) {
                        INHERITABLE.fetch_or(1 << index, Ordering::SeqCst);
                    }
                }
            }
            // It reads the file it inherited.
            if call(ctx, memory, "ReadFile", &[FILES[0].load(Ordering::SeqCst), BUFFER, 5, OUT, 0]) == 1 {
                READ.store(memory.read_u32(OUT).unwrap_or(0), Ordering::SeqCst);
            }
            0
        }
        let (ctx, mut memory) = parent(child);
        std::fs::write(crate::win32::crt::drive_root().join("DATA.TXT"), b"hello").unwrap();
        let _ = memory.write_bytes(COMMAND + 0x40, b"C:\\DATA.TXT\0");
        let open = |memory: &mut Sparse, security: u32| {
            // CreateFileA(name, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, security, OPEN_EXISTING, 0, 0)
            let handle = call(&ctx, memory, "CreateFileA", &[COMMAND + 0x40, 0x8000_0000, 3, security, 3, 0, 0]);
            assert_ne!(handle, u32::MAX);
            handle
        };
        let yes = attributes(&mut memory, true);
        let inheritable = open(&mut memory, yes);
        let plain = open(&mut memory, 0);
        let no = attributes(&mut memory, false);
        let said_no = open(&mut memory, no);
        let later = open(&mut memory, 0);
        assert_eq!(call(&ctx, &mut memory, "SetHandleInformation", &[later, 1, 1]), 1);
        // An inheritable duplicate of one that is not.
        assert_eq!(call(&ctx, &mut memory, "DuplicateHandle", &[u32::MAX, plain, u32::MAX, OUT, 0, 1, 2]), 1);
        let duplicate = memory.read_u32(OUT).unwrap();
        assert_ne!(duplicate, plain);
        let yes = attributes(&mut memory, true);
        let taken_back = open(&mut memory, yes);
        assert_eq!(call(&ctx, &mut memory, "SetHandleInformation", &[taken_back, 1, 0]), 1);
        let files = [inheritable, plain, said_no, later, duplicate, taken_back];
        for (index, (file, inherits)) in files.iter().zip([1, 0, 0, 1, 1, 0]).enumerate() {
            FILES[index].store(*file, Ordering::SeqCst);
            assert_eq!(call(&ctx, &mut memory, "GetHandleInformation", &[*file, OUT]), 1);
            assert_eq!(memory.read_u32(OUT), Some(inherits), "file {index} in the parent");
        }
        // Without bInheritHandles: none.
        let (process, _) = create_process(&ctx, &mut memory, false, 0, None);
        assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[process, INFINITE]), 0);
        assert_eq!(OWNED.load(Ordering::SeqCst), 0);
        let (process, _) = create_process(&ctx, &mut memory, true, 0, None);
        assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[process, INFINITE]), 0);
        assert_eq!(OWNED.load(Ordering::SeqCst), 0b01_1001, "the inheritable ones, by their numbers");
        assert_eq!(INHERITABLE.load(Ordering::SeqCst), 0b01_1001, "and inheritable in the child too");
        assert_eq!(READ.load(Ordering::SeqCst), 5);
        // The duplicate is a handle of its own: closing it leaves the
        // file it was made from open (#300).
        assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[duplicate]), 1);
        assert_eq!(call(&ctx, &mut memory, "ReadFile", &[plain, BUFFER, 5, OUT, 0]), 1);
        assert_eq!(memory.read_bytes(BUFFER, 5).unwrap(), b"hello");
        // DUPLICATE_CLOSE_SOURCE closes a file's source.
        assert_eq!(call(&ctx, &mut memory, "DuplicateHandle", &[u32::MAX, said_no, u32::MAX, OUT, 0, 0, 3]), 1);
        assert!(!ctx.shared.borrow().files.contains_key(&said_no));
        assert!(ctx.shared.borrow().files.contains_key(&memory.read_u32(OUT).unwrap()));
    }

    #[test]
    fn a_child_inherits_its_parents_inheritable_process_and_thread_handles_by_number() {
        // #299: process and thread handles were never inherited. The
        // parent hands one child a handle to itself (DuplicateHandle of
        // GetCurrentProcess, inheritable), to one of its threads
        // (OpenThread, inheritable) and to its other child (made
        // inheritable with SetHandleInformation); the child waits for its
        // sibling to end through that one.
        const SYNCHRONIZE: u32 = 0x0010_0000;
        static SLEEPER: AtomicU32 = AtomicU32::new(0);
        static GO: AtomicBool = AtomicBool::new(false);
        static HANDLES: [AtomicU32; 5] = [const { AtomicU32::new(0) }; 5];
        static OWNED: AtomicU32 = AtomicU32::new(0);
        static INHERITABLE: AtomicU32 = AtomicU32::new(0);
        static SEEN: [AtomicU32; 6] = [const { AtomicU32::new(0) }; 6];
        fn child(ctx: &ApiContext, memory: &mut Sparse) -> u32 {
            let pid = ctx.shared.borrow().pid;
            while SLEEPER.load(Ordering::SeqCst) == 0 {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            if pid == SLEEPER.load(Ordering::SeqCst) {
                while !GO.load(Ordering::SeqCst) {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                return 5;
            }
            let handle = |index: usize| HANDLES[index].load(Ordering::SeqCst);
            for index in 0..HANDLES.len() {
                if ctx.shared.borrow().sync.objects.contains_key(&handle(index)) {
                    OWNED.fetch_or(1 << index, Ordering::SeqCst);
                    if call(ctx, memory, "GetHandleInformation", &[handle(index), OUT]) == 1 && memory.read_u32(OUT) == Some(1) {
                        INHERITABLE.fetch_or(1 << index, Ordering::SeqCst);
                    }
                }
            }
            SEEN[0].store(call(ctx, memory, "GetProcessId", &[handle(0)]), Ordering::SeqCst);
            SEEN[1].store(crate::win32::sync::thread_id_of(ctx, memory, handle(1)).unwrap_or(0), Ordering::SeqCst);
            SEEN[2].store(call(ctx, memory, "WaitForSingleObject", &[handle(0), 0]), Ordering::SeqCst);
            SEEN[3].store(call(ctx, memory, "WaitForSingleObject", &[handle(1), 0]), Ordering::SeqCst);
            // Its sibling's end, through the handle it inherited.
            SEEN[4].store(call(ctx, memory, "WaitForSingleObject", &[handle(2), INFINITE]), Ordering::SeqCst);
            if call(ctx, memory, "GetExitCodeProcess", &[handle(2), OUT]) == 1 {
                SEEN[5].store(memory.read_u32(OUT).unwrap_or(0), Ordering::SeqCst);
            }
            0
        }
        let (ctx, mut memory) = parent(child);
        let me = ctx.shared.borrow().pid;
        let (sleeper, _) = create_process(&ctx, &mut memory, false, 0, None);
        let sleeper_pid = memory.read_u32(INFO + 8).unwrap();
        assert_eq!(call(&ctx, &mut memory, "SetHandleInformation", &[sleeper, 1, 1]), 1);
        let duplicate = |memory: &mut Sparse, inherit: u32| {
            assert_eq!(call(&ctx, memory, "DuplicateHandle", &[u32::MAX, u32::MAX, u32::MAX, OUT, 0, inherit, 2]), 1);
            memory.read_u32(OUT).unwrap()
        };
        let myself = duplicate(&mut memory, 1);
        let private = duplicate(&mut memory, 0);
        assert!(myself != u32::MAX && private != myself, "handles of their own, not the pseudo handle");
        let thread_id = crate::win32::tid::new_thread(me);
        let thread = call(&ctx, &mut memory, "OpenThread", &[SYNCHRONIZE, 1, thread_id]);
        let opened = call(&ctx, &mut memory, "OpenProcess", &[SYNCHRONIZE, 0, sleeper_pid]);
        let handles = [myself, thread, sleeper, private, opened];
        for (index, (&handle, inherits)) in handles.iter().zip([1, 1, 1, 0, 0]).enumerate() {
            assert_ne!(handle, 0);
            HANDLES[index].store(handle, Ordering::SeqCst);
            assert_eq!(call(&ctx, &mut memory, "GetHandleInformation", &[handle, OUT]), 1);
            assert_eq!(memory.read_u32(OUT), Some(inherits), "handle {index} in the parent");
        }
        let (watcher, _) = create_process(&ctx, &mut memory, true, 0, None);
        SLEEPER.store(sleeper_pid, Ordering::SeqCst);
        std::thread::sleep(std::time::Duration::from_millis(20));
        GO.store(true, Ordering::SeqCst);
        assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[watcher, INFINITE]), 0);
        crate::win32::tid::thread_ended(thread_id);
        assert_eq!(OWNED.load(Ordering::SeqCst), 0b111, "the inheritable ones, by their numbers");
        assert_eq!(INHERITABLE.load(Ordering::SeqCst), 0b111, "and inheritable in the child too");
        assert_eq!(SEEN[0].load(Ordering::SeqCst), me, "its parent");
        assert_eq!(SEEN[1].load(Ordering::SeqCst), thread_id, "its parent's thread");
        assert_eq!(SEEN[2].load(Ordering::SeqCst), WAIT_TIMEOUT, "its parent runs");
        assert_eq!(SEEN[3].load(Ordering::SeqCst), WAIT_TIMEOUT, "so does the thread");
        assert_eq!(SEEN[4].load(Ordering::SeqCst), 0, "its sibling ended");
        assert_eq!(SEEN[5].load(Ordering::SeqCst), 5);
    }

    /// SetWaitableTimer(timer, now): due at once (a relative due time of
    /// 100 ns), no period, no routine.
    fn set_timer_now(ctx: &ApiContext, memory: &mut Sparse, timer: u32) -> u32 {
        let _ = memory.write_bytes(BUFFER + 0x100, &(-1i64).to_le_bytes());
        call(ctx, memory, "SetWaitableTimer", &[timer, BUFFER + 0x100, 0, 0, 0, 0])
    }

    #[test]
    fn a_child_inherits_its_parents_inheritable_waitable_timers_by_number() {
        // #306: a timer made inheritable (CreateWaitableTimer's
        // SECURITY_ATTRIBUTES, which was not read, SetHandleInformation,
        // an inheritable DuplicateHandle) never reached the child: `kobj`
        // had no timers, and `handed_down` knew processes and threads only.
        static HANDLES: [AtomicU32; 4] = [const { AtomicU32::new(0) }; 4];
        static OWNED: AtomicU32 = AtomicU32::new(0);
        static SET: AtomicU32 = AtomicU32::new(0);
        fn child(ctx: &ApiContext, memory: &mut Sparse) -> u32 {
            let pid = ctx.shared.borrow().pid;
            for (index, handle) in HANDLES.iter().enumerate() {
                let handle = handle.load(Ordering::SeqCst);
                if kobj::with(|k| k.owns(pid, handle)) {
                    OWNED.fetch_or(1 << index, Ordering::SeqCst);
                }
                // The child sets each it has; its parent sees it.
                if set_timer_now(ctx, memory, handle) == 1 {
                    SET.fetch_or(1 << index, Ordering::SeqCst);
                }
            }
            0
        }
        let (ctx, mut memory) = parent(child);
        let sa = attributes(&mut memory, true);
        // 0: inheritable in its Create call.
        let made = call(&ctx, &mut memory, "CreateWaitableTimerA", &[sa, 1, 0]);
        // 1: made inheritable afterwards.
        let later = call(&ctx, &mut memory, "CreateWaitableTimerA", &[0, 1, 0]);
        assert_eq!(call(&ctx, &mut memory, "SetHandleInformation", &[later, 1, 1]), 1);
        // 2: an inheritable copy of one that is not.
        let original = call(&ctx, &mut memory, "CreateWaitableTimerA", &[0, 1, 0]);
        assert_eq!(call(&ctx, &mut memory, "DuplicateHandle", &[u32::MAX, original, u32::MAX, OUT, 0, 1, 2]), 1);
        let copy = memory.read_u32(OUT).unwrap();
        // 3: not inheritable.
        let kept = call(&ctx, &mut memory, "CreateWaitableTimerA", &[0, 1, 0]);
        let handles = [made, later, copy, kept];
        assert!(handles.iter().all(|&h| h != 0) && copy != original);
        for (index, &handle) in handles.iter().enumerate() {
            HANDLES[index].store(handle, Ordering::SeqCst);
            assert_eq!(call(&ctx, &mut memory, "GetHandleInformation", &[handle, OUT]), 1);
            assert_eq!(memory.read_u32(OUT), Some(u32::from(index != 3)), "handle {index} in the parent");
        }
        let (process, _) = create_process(&ctx, &mut memory, true, 0, None);
        assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[process, INFINITE]), 0);
        assert_eq!(OWNED.load(Ordering::SeqCst), 0b0111, "the inheritable ones, by their numbers");
        assert_eq!(SET.load(Ordering::SeqCst), 0b0111, "the child sets the ones it has");
        for handle in [made, later, copy, original] {
            assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[handle, 0]), 0, "{handle:#x}: set by the child");
        }
        assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[kept, 0]), WAIT_TIMEOUT);
    }

    #[test]
    fn duplicate_handle_in_its_own_process_gives_a_handle_of_its_own_for_every_kind() {
        // #300: a duplicate of an event, mutex or semaphore (or a process
        // handle) of the process's own was the source's number itself.
        let (ctx, mut memory) = parent(|_, _| 0);
        let duplicate = |memory: &mut Sparse, handle: u32| {
            assert_eq!(call(&ctx, memory, "DuplicateHandle", &[u32::MAX, handle, u32::MAX, OUT, 0, 0, 2]), 1);
            let copy = memory.read_u32(OUT).unwrap();
            assert!(copy != handle && copy != 0, "{handle:#x}: a new handle");
            copy
        };
        let event = call(&ctx, &mut memory, "CreateEventA", &[0, 1, 0, 0]);
        let copy = duplicate(&mut memory, event);
        // The same object: what one sets, the other sees.
        assert_eq!(call(&ctx, &mut memory, "SetEvent", &[copy]), 1);
        assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[event, 0]), 0);
        assert_eq!(call(&ctx, &mut memory, "ResetEvent", &[event]), 1);
        assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[copy, 0]), WAIT_TIMEOUT);
        // Closing the copy leaves the source as it was.
        assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[copy]), 1);
        assert_eq!(call(&ctx, &mut memory, "SetEvent", &[event]), 1);
        assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[event, 0]), 0);
        // And the other way round.
        let copy = duplicate(&mut memory, event);
        assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[event]), 1);
        assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[copy, 0]), 0);
        let semaphore = call(&ctx, &mut memory, "CreateSemaphoreA", &[0, 0, 2, 0]);
        let copy = duplicate(&mut memory, semaphore);
        assert_eq!(call(&ctx, &mut memory, "ReleaseSemaphore", &[copy, 1, 0]), 1);
        assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[copy]), 1);
        assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[semaphore, 0]), 0);
        assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[semaphore, 0]), WAIT_TIMEOUT);
        let mutex = call(&ctx, &mut memory, "CreateMutexA", &[0, 0, 0]);
        let copy = duplicate(&mut memory, mutex);
        assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[copy, 0]), 0);
        assert_eq!(call(&ctx, &mut memory, "ReleaseMutex", &[mutex]), 1, "the owner releases it by either handle");
        assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[copy]), 1);
        assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[mutex, 0]), 0);
        // A waitable timer (#306): the copy was the source's own number.
        let timer = call(&ctx, &mut memory, "CreateWaitableTimerA", &[0, 1, 0]);
        let copy = duplicate(&mut memory, timer);
        assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[timer, 0]), WAIT_TIMEOUT, "not set");
        assert_eq!(set_timer_now(&ctx, &mut memory, copy), 1);
        assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[timer, 0]), 0, "set through the copy");
        assert_eq!(call(&ctx, &mut memory, "CancelWaitableTimer", &[timer]), 1);
        assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[copy, 0]), WAIT_TIMEOUT, "cancelled through the source");
        assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[copy]), 1);
        assert_eq!(set_timer_now(&ctx, &mut memory, timer), 1);
        assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[timer, INFINITE]), 0, "the source fires with its copy closed");
        // A process's handle: the same process.
        let (process, thread) = create_process(&ctx, &mut memory, false, 0, None);
        let copy = duplicate(&mut memory, process);
        assert_eq!(call(&ctx, &mut memory, "GetProcessId", &[copy]), call(&ctx, &mut memory, "GetProcessId", &[process]));
        assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[copy, INFINITE]), 0);
        assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[copy]), 1);
        assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[process, 0]), 0);
        duplicate(&mut memory, thread);
    }

    /// An ADVAPI32 call, as a 32-bit program makes it.
    fn advapi(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
        let args = Args::new(args.iter().map(|&a| u64::from(a)).collect(), false);
        SystemCalls::call(ctx, memory, "ADVAPI32.dll", &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}")).value
    }

    /// A call to `dll`, as a 32-bit program makes it.
    fn call_in(ctx: &ApiContext, memory: &mut Sparse, dll: &str, name: &str, args: &[u32]) -> u32 {
        let args = Args::new(args.iter().map(|&a| u64::from(a)).collect(), false);
        SystemCalls::call(ctx, memory, dll, &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}")).value
    }

    #[test]
    fn duplicate_handle_of_a_keyed_event_snapshot_or_transaction_names_the_same_object() {
        // #335: these came back as the source's own number.
        const ZERO: u32 = 0x1400;
        const STATUS_INVALID_HANDLE: u32 = 0xC000_0008;
        let (ctx, mut memory) = parent(|_, _| 0);
        let duplicate = |memory: &mut Sparse, handle: u32| {
            assert_eq!(call(&ctx, memory, "DuplicateHandle", &[u32::MAX, handle, u32::MAX, OUT, 0, 0, 2]), 1, "{handle:#x}");
            let copy = memory.read_u32(OUT).unwrap();
            assert!(copy != handle && copy != 0, "{handle:#x}: a new handle");
            copy
        };
        // A keyed event: released through the copy, taken through the
        // source; the copy closed, the source works on.
        let _ = memory.write_bytes(ZERO, &[0; 8]);
        assert_eq!(call_in(&ctx, &mut memory, "ntdll.dll", "NtCreateKeyedEvent", &[OUT, 0xC000_0000, 0, 0]), 0);
        let event = memory.read_u32(OUT).unwrap();
        let copy = duplicate(&mut memory, event);
        assert_eq!(call_in(&ctx, &mut memory, "ntdll.dll", "NtReleaseKeyedEvent", &[copy, 0x5000, 0, 0]), 0);
        assert_eq!(call_in(&ctx, &mut memory, "ntdll.dll", "NtWaitForKeyedEvent", &[event, 0x5000, 0, ZERO]), 0, "one event");
        assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[copy]), 1);
        assert_eq!(call_in(&ctx, &mut memory, "ntdll.dll", "NtReleaseKeyedEvent", &[copy, 0x5000, 0, 0]), STATUS_INVALID_HANDLE);
        assert_eq!(call_in(&ctx, &mut memory, "ntdll.dll", "NtReleaseKeyedEvent", &[event, 0x5000, 0, 0]), 0);
        assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[event]), 1);
        assert_eq!(call_in(&ctx, &mut memory, "ntdll.dll", "NtWaitForKeyedEvent", &[event, 0x5000, 0, ZERO]), STATUS_INVALID_HANDLE);
        // A toolhelp snapshot: both handles read one list, from one
        // position (as both name one section on Windows).
        let processes = |memory: &mut Sparse, handles: &[u32]| {
            let _ = memory.write_u32(BUFFER, 296);
            let mut listed = u32::from(call(&ctx, memory, "Process32First", &[handles[0], BUFFER]) == 1);
            for turn in 1.. {
                if call(&ctx, memory, "Process32Next", &[handles[turn % handles.len()], BUFFER]) != 1 {
                    break;
                }
                listed += 1;
            }
            listed
        };
        let snapshot = call(&ctx, &mut memory, "CreateToolhelp32Snapshot", &[2, 0]);
        assert_ne!(snapshot, u32::MAX);
        let all = processes(&mut memory, &[snapshot]);
        assert!(all >= 1);
        let copy = duplicate(&mut memory, snapshot);
        assert_eq!(processes(&mut memory, &[snapshot, copy]), all, "one position for both handles");
        assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[snapshot]), 1);
        assert_eq!(processes(&mut memory, &[copy]), all, "the copy works on");
        assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[copy]), 1);
        assert_eq!(call(&ctx, &mut memory, "Process32First", &[copy, BUFFER]), 0);
        // A KTM transaction lives while either handle is open: the source
        // closed, it commits through the copy.
        let transaction = call_in(&ctx, &mut memory, "ktmw32.dll", "CreateTransaction", &[0, 0, 0, 0, 0, 0, 0]);
        assert_ne!(transaction, u32::MAX);
        let copy = duplicate(&mut memory, transaction);
        assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[transaction]), 1);
        assert_eq!(call_in(&ctx, &mut memory, "ktmw32.dll", "CommitTransaction", &[transaction]), 0, "the closed handle");
        assert_eq!(call_in(&ctx, &mut memory, "ktmw32.dll", "CommitTransaction", &[copy]), 1);
        assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[copy]), 1);
        // And the other way round.
        let transaction = call_in(&ctx, &mut memory, "ktmw32.dll", "CreateTransaction", &[0, 0, 0, 0, 0, 0, 0]);
        let copy = duplicate(&mut memory, transaction);
        assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[copy]), 1);
        assert_eq!(call_in(&ctx, &mut memory, "ktmw32.dll", "CommitTransaction", &[transaction]), 1);
        assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[transaction]), 1);
    }

    #[test]
    fn duplicate_handle_of_a_registry_key_or_token_is_a_handle_of_its_own_and_a_search_has_none() {
        // #329: these came back as the source's own number, so closing
        // the "copy" closed the original.
        const HKCU: u32 = 0x8000_0001;
        const NAME: u32 = 0x1400;
        const DATA: u32 = 0x1500;
        const SIZE: u32 = 0x1600;
        let (ctx, mut memory) = parent(|_, _| 0);
        let duplicate = |memory: &mut Sparse, handle: u32, options: u32| {
            assert_eq!(call(&ctx, memory, "DuplicateHandle", &[u32::MAX, handle, u32::MAX, OUT, 0, 0, options]), 1, "{handle:#x}");
            let copy = memory.read_u32(OUT).unwrap();
            assert!(copy != handle && copy != 0, "{handle:#x}: a new handle");
            copy
        };
        // A registry key: the copy names the same key.
        let _ = memory.write_bytes(NAME, b"Software\\OTW Duplicate\0");
        assert_eq!(advapi(&ctx, &mut memory, "RegCreateKeyA", &[HKCU, NAME, OUT]), 0);
        let key = memory.read_u32(OUT).unwrap();
        let copy = duplicate(&mut memory, key, 2);
        let _ = memory.write_bytes(NAME, b"Value\0");
        let _ = memory.write_bytes(DATA, b"seven\0");
        assert_eq!(advapi(&ctx, &mut memory, "RegSetValueExA", &[copy, NAME, 0, 1, DATA, 6]), 0);
        let query = |memory: &mut Sparse, key: u32| {
            let _ = memory.write_bytes(DATA, &[0; 8]);
            let _ = memory.write_u32(SIZE, 8);
            let status = advapi(&ctx, memory, "RegQueryValueExA", &[key, NAME, 0, 0, DATA, SIZE]);
            (status, memory.read_bytes(DATA, 5).unwrap())
        };
        assert_eq!(query(&mut memory, key), (0, b"seven".to_vec()), "written through the copy, read through the source");
        // Closing the copy (CloseHandle closes a key, as RegCloseKey does)
        // leaves the source open.
        assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[copy]), 1);
        assert_eq!(query(&mut memory, key).0, 0);
        assert_ne!(query(&mut memory, copy).0, 0, "the copy is closed");
        // And the other way round, with DUPLICATE_CLOSE_SOURCE.
        let copy = duplicate(&mut memory, key, 3);
        assert_eq!(query(&mut memory, copy), (0, b"seven".to_vec()));
        assert_ne!(query(&mut memory, key).0, 0, "the source is closed");
        assert_eq!(advapi(&ctx, &mut memory, "RegCloseKey", &[copy]), 0);
        // A token (OpenProcessToken): a handle of its own to the same token.
        // (A Windows NT program's: Windows 95 had no tokens.)
        ctx.shared.borrow_mut().needs_nt = true;
        assert_eq!(advapi(&ctx, &mut memory, "OpenProcessToken", &[u32::MAX, 0x8, OUT]), 1);
        let token = memory.read_u32(OUT).unwrap();
        let copy = duplicate(&mut memory, token, 2);
        assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[copy]), 1);
        // TokenUser through the source still works.
        assert_eq!(advapi(&ctx, &mut memory, "GetTokenInformation", &[token, 1, BUFFER, 0x100, SIZE]), 1);
        // A FindFirstFile search is no kernel object: it has no duplicate,
        // and the search goes on.
        let _ = memory.write_bytes(NAME, b"C:\\*\0");
        let search = call(&ctx, &mut memory, "FindFirstFileA", &[NAME, BUFFER]);
        assert_ne!(search, u32::MAX);
        assert_eq!(call(&ctx, &mut memory, "DuplicateHandle", &[u32::MAX, search, u32::MAX, OUT, 0, 0, 2]), 0);
        assert_eq!(call(&ctx, &mut memory, "GetLastError", &[]), 6, "ERROR_INVALID_HANDLE");
        assert_eq!(call(&ctx, &mut memory, "FindClose", &[search]), 1);
    }

    #[test]
    fn terminating_a_running_child_ends_it_with_the_code_given() {
        static PIPE_WRITE: AtomicU32 = AtomicU32::new(0);
        fn child(ctx: &ApiContext, _: &mut Sparse) -> u32 {
            let pid = ctx.shared.borrow().pid;
            assert!(kobj::with(|k| k.owns(pid, PIPE_WRITE.load(Ordering::SeqCst))));
            // Busy until it is ended from outside.
            while !kobj::terminated(pid) {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            0
        }
        let (ctx, mut memory) = parent(child);
        let (read, write_end) = pipe(&ctx, &mut memory);
        PIPE_WRITE.store(write_end, Ordering::SeqCst);
        let (process, _) = create_process(&ctx, &mut memory, true, 0, None);
        assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[write_end]), 1);
        assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[process, 20]), WAIT_TIMEOUT);
        assert_eq!(call(&ctx, &mut memory, "TerminateProcess", &[process, 42]), 1);
        assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[process, INFINITE]), 0);
        assert_eq!(exit_code(&ctx, &mut memory, "GetExitCodeProcess", process), 42);
        // Its handles closed with it: the pipe it could write to is broken.
        assert_eq!(read_all(&ctx, &mut memory, read), b"");
    }

    #[test]
    fn a_child_is_given_its_parents_file_as_standard_output() {
        // A 32-bit parent's own file (not a kernel object), inheritable, as
        // the child's standard output: the child gets the same open file
        // by its number (#1209).
        fn child(ctx: &ApiContext, memory: &mut Sparse) -> u32 {
            let out = call(ctx, memory, "GetStdHandle", &[(-11i32) as u32]);
            assert!(ctx.shared.borrow().files.contains_key(&out));
            u32::from(write(ctx, memory, out, b"logged") != 1)
        }
        let (ctx, mut memory) = parent(child);
        let _ = memory.write_bytes(COMMAND + 0x40, b"C:\\LOG.TXT\0");
        // SECURITY_ATTRIBUTES: length, descriptor, bInheritHandle.
        let _ = memory.write_bytes(OUT + 8, &[12, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0]);
        // CreateFileA(name, GENERIC_WRITE, 0, &sa, CREATE_ALWAYS, 0, 0)
        let file = call(&ctx, &mut memory, "CreateFileA", &[COMMAND + 0x40, 0x4000_0000, 0, OUT + 8, 2, 0, 0]);
        assert_ne!(file, u32::MAX);
        let (process, _) = create_process(&ctx, &mut memory, true, 0, Some([0, file, 0]));
        assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[process, INFINITE]), 0);
        assert_eq!(exit_code(&ctx, &mut memory, "GetExitCodeProcess", process), 0);
        assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[file]), 1);
        let root = crate::win32::crt::drive_root();
        assert_eq!(std::fs::read(root.join("LOG.TXT")).unwrap(), b"logged");
    }

    #[test]
    fn the_scripted_input_is_lent_to_a_child_and_given_back_when_it_ends() {
        let (ctx, _) = parent(|_, _| 0);
        let parent_pid = ctx.shared.borrow().pid;
        ctx.shared.borrow_mut().gui.script = Some(["a", "b"].map(String::from).into());
        let mut child = prepare(&ctx, b"C:\\CHILD.EXE", b"", b"", LaunchOptions::default(), false);
        let state = child.state();
        // It takes it up when it first looks for input.
        assert_eq!(state.borrow().gui.script, Some(Default::default()));
        assert!(reclaim(&state));
        assert_eq!(state.borrow().gui.script, Some(["a", "b"].map(String::from).into()));
        // Meanwhile the parent has none: it neither reads OTW_INPUT again
        // nor counts as idle.
        assert!(ctx.shared.borrow().gui.script_lent);
        assert!(!crate::win32::user::feed_script(&ctx));
        assert_eq!(ctx.shared.borrow().gui.script, Some(Default::default()));
        state.borrow_mut().gui.script.as_mut().unwrap().pop_front();
        ended(&state, 0);
        assert!(reclaim_script(&ctx));
        assert!(!ctx.shared.borrow().gui.script_lent);
        assert_eq!(ctx.shared.borrow().gui.script, Some(["b"].map(String::from).into()));
        // A helper takes none.
        let mut helper = prepare(&ctx, b"C:\\CHILD.EXE", b"", b"", LaunchOptions::default(), true);
        assert!(!ctx.shared.borrow().gui.script_lent);
        let helper_state = helper.state();
        assert_eq!(helper_state.borrow().gui.script, Some(Default::default()));
        assert!(helper_state.borrow().helper);
        ended(&helper_state, 0);
        let _ = parent_pid;
    }

    #[test]
    fn an_empty_script_given_back_leaves_a_program_that_has_not_read_its_own_to_read_otw_input() {
        // #383: vc_redist (OTW_INPUT empty) lent its first program's empty
        // script to the copies of itself it started; they gave it back to
        // process 1 after the first program had ended. The next run's first
        // program, process 1 again, took that up as its script before
        // reading OTW_INPUT, and NotepadNext's installer waited on its
        // first page for clicks that never came.
        let mut shared = SharedState::default();
        assert_eq!(shared.gui.script, None);
        take_back(&mut shared, Script::default());
        assert_eq!(shared.gui.script, None, "it still reads OTW_INPUT on first use");
        // One that had its script (lent, waiting) keeps what it has.
        shared.gui.script = Some(["t 3"].map(String::from).into());
        take_back(&mut shared, Script::default());
        assert_eq!(shared.gui.script, Some(["t 3"].map(String::from).into()));
        // What is left of a script comes back before what it has.
        take_back(&mut shared, Script { commands: ["d", "u"].map(String::from).into(), wait: 0, until: None });
        assert_eq!(shared.gui.script, Some(["d", "u", "t 3"].map(String::from).into()));
    }

    #[test]
    fn a_new_run_drops_what_the_last_runs_programs_gave_back_to_process_1() {
        // #383: kept in the kernel objects, which outlive a run in one
        // process (a test that runs vc_redist, then an installer, then the
        // program), it was taken up by the next run's first program.
        let mut k = kobj::Kernel::default();
        k.scripts.insert(1, Script::default());
        k.scripts.insert(0x100c, Script { commands: ["d"].map(String::from).into(), wait: 0, until: None });
        new_run_in(&mut k);
        assert!(!k.scripts.contains_key(&1));
        assert!(k.scripts.contains_key(&0x100c), "a running program's is its own");
    }

    #[test]
    fn a_new_runs_first_program_is_not_the_parent_of_what_the_last_one_left_running() {
        // #761: notepadpp_unicode's installer (process 1) started Notepad++
        // (0x1014) from its Finish page and ended; Notepad++ ran on. The
        // next run's Notepad++, process 1 again, found 0x1014's window in
        // front, took it for its child's and handed it its whole script:
        // its own window never had its Alt+F4.
        let mut k = kobj::Kernel::default();
        k.processes.insert(1, kobj::Process { exit: Some(0), ..Default::default() });
        k.processes.insert(0x1014, kobj::Process { parent: 1, ..Default::default() });
        k.processes.insert(0x1020, kobj::Process { parent: 0x1014, ..Default::default() });
        k.set_foreground(0x1014, 0x201000);
        assert_eq!(script_destination(&k, 1, "k 13"), Some(0x1014), "the family it was");
        new_run_in(&mut k);
        // The new process 1.
        k.processes.insert(1, kobj::Process::default());
        assert!(!crate::win32::foreground::descends(&k, 0x1014, 1));
        assert!(!crate::win32::foreground::descends(&k, 0x1020, 1));
        assert!(crate::win32::foreground::descends(&k, 0x1020, 0x1014), "their own family stays");
        assert_eq!(script_destination(&k, 1, "k 13"), None);
        // The desktop has the foreground: the new program's window takes it.
        assert_eq!((k.foreground.pid, k.foreground.hwnd), (0, 0));
        assert!(k.take_foreground(1, 0x1000));
        // What it starts in this run is its family.
        k.processes.insert(0x1030, kobj::Process { parent: 1, ..Default::default() });
        k.set_foreground(0x1030, 0x202000);
        assert_eq!(script_destination(&k, 1, "k 13"), Some(0x1030));
    }

    #[test]
    fn a_run_stops_what_its_first_program_left_running_and_names_it() {
        // #762: the installer (process 1) started Notepad++ (0x1014) from
        // its Finish page and ended; Notepad++ had started a helper
        // (0x1020, created suspended, never resumed). The run ends with
        // the installer, and both are stopped, as a job object ends its
        // processes; a program of no one's (a service, 0x1030) and one
        // that ended (0x1040) are left as they are.
        //
        // The ids are drawn as a process's are, not written out: ending a
        // process, even one of a kernel of the test's own, gives up its
        // file locks and share modes in the tables every test shares, and
        // 0x1014 and 0x1020 were the ids of the fifth and eighth process
        // or thread the test run made. A test of the locks that ran as
        // one of them lost its lock halfway (#1210).
        assert_eq!(Leftovers::default(), Leftovers::Stop, "unless the caller asks to wait or leave them");
        let [npp, helper, service, done] = [(); 4].map(|()| crate::win32::tid::next_id());
        let mut k = kobj::Kernel::default();
        k.processes.insert(1, kobj::Process { exit: Some(0), image: "npp.Installer.exe".into(), ..Default::default() });
        k.processes.insert(npp, kobj::Process { parent: 1, image: "notepad++.exe".into(), ..Default::default() });
        k.processes.insert(helper, kobj::Process { parent: npp, suspended: true, image: "helper.exe".into(), ..Default::default() });
        k.processes.insert(service, kobj::Process { parent: 0, image: "msiexec.exe".into(), ..Default::default() });
        k.processes.insert(done, kobj::Process { parent: 1, exit: Some(0), image: "done.exe".into(), ..Default::default() });
        let left = vec![(npp, "notepad++.exe".to_string()), (helper, "helper.exe".to_string())];
        assert_eq!(leftovers_in(&k), left);
        assert_eq!(stop_leftovers_in(&mut k), left, "what was stopped, named");
        assert_eq!(unreleased_in(&k, &[npp, helper]), [npp, helper], "the run waits until their runner lets them go");
        for pid in [npp, helper] {
            let process = &k.processes[&pid];
            assert_eq!(process.exit, Some(STOPPED_EXIT_CODE), "{pid:#x} ended");
            // Its threads see it and stop: waits return, a suspended
            // one is not resumed but leaves its wait to be resumed.
            assert!(process.terminated, "{pid:#x} was ended by another");
        }
        assert_eq!(k.processes[&service].exit, None, "not the run's");
        assert_eq!(k.processes[&done].exit, Some(0), "its own exit code stays");
        assert!(leftovers_in(&k).is_empty());
        assert!(stop_leftovers_in(&mut k).is_empty(), "nothing is stopped twice");
        // The next run then starts with nothing of this one's running.
        new_run_in(&mut k);
        k.processes.insert(1, kobj::Process::default());
        assert!(leftovers_in(&k).is_empty());
    }

    #[test]
    fn a_program_started_is_known_by_its_file_name() {
        // What a run says it stopped (#762).
        let (ctx, _) = parent(|_, _| 0);
        let mut child = prepare(&ctx, b"C:\\Program Files\\Notepad++\\notepad++.exe", b"", b"", LaunchOptions::default(), false);
        assert_eq!(kobj::with(|k| k.processes[&child.pid].image.clone()), "notepad++.exe");
        ended(&child.state(), 0);
    }

    #[test]
    fn a_stopped_program_is_waited_for_until_its_runner_lets_it_go() {
        // #762: a run stops what its first program left, then waits until
        // each is let go (`ended`: its script given back), not until its
        // host thread ends (it once parked for good on the Linux runner,
        // #770: the stopped Notepad++ of notepadpp's installer did, and
        // the run waited its whole 30 s for nothing).
        let (ctx, _) = parent(|_, _| 0);
        let mut child = prepare(&ctx, b"C:\\CHILD.EXE", b"", b"", LaunchOptions::default(), false);
        let pid = child.pid;
        kobj::with(|k| {
            k.processes.get_mut(&pid).unwrap().terminated = true;
            assert!(k.end(pid, STOPPED_EXIT_CODE));
        });
        assert_eq!(kobj::exit_code(pid), Some(STOPPED_EXIT_CODE), "it has ended");
        assert_eq!(unreleased(&[pid]), [pid], "but is not let go yet");
        ended(&child.state(), STOPPED_EXIT_CODE);
        assert!(unreleased(&[pid]).is_empty());
        assert_eq!(kobj::exit_code(pid), Some(STOPPED_EXIT_CODE), "the code it was stopped with stays");
        // One the kernel objects never knew is nothing to wait for.
        assert!(unreleased(&[0xFFFF_FFF0]).is_empty());
    }

    #[test]
    fn the_headless_runner_waits_for_the_program_holding_the_script_its_first_one_lent() {
        // #87: the first program (process 1 of the headless runner) starts
        // another, lends it the script and exits: the run ends only after
        // the one it started does.
        static GO: AtomicBool = AtomicBool::new(false);
        fn child(_: &ApiContext, _: &mut Sparse) -> u32 {
            while !GO.load(Ordering::SeqCst) {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            0
        }
        let (ctx, mut memory) = parent(child);
        ctx.shared.borrow_mut().pid = 1;
        ctx.shared.borrow_mut().gui.script = Some(["t 60", "s shot.ppm", "q"].map(String::from).into());
        let (process, _) = create_process(&ctx, &mut memory, false, 0, None);
        let pid = call(&ctx, &mut memory, "GetProcessId", &[process]);
        assert!(kobj::with(|k| k.script_holders.contains(&pid)), "it holds the script");
        let waiter = std::thread::spawn(|| {
            wait_for_script_holders(std::time::Duration::from_millis(5));
            std::time::Instant::now()
        });
        std::thread::sleep(std::time::Duration::from_millis(150));
        assert!(!waiter.is_finished(), "the run waits while the program it started runs");
        let released = std::time::Instant::now();
        GO.store(true, Ordering::SeqCst);
        let done = waiter.join().unwrap();
        assert!(done >= released, "it ended only after the second program did");
        assert!(!kobj::with(|k| k.script_held()));
        // The script it never took up came back to process 1. Taken back
        // here: left in the kernel objects, which every test shares, the
        // next test running as process 1 (`ApiContext::default()`) took
        // it up as its own and waited 60 s at its "t 60" (#272).
        // (Another test running as process 1 meanwhile may have taken it
        // first: either way none is left.)
        let _ = reclaim_script(&ctx);
        assert!(kobj::with(|k| !k.scripts.contains_key(&1)));
    }

    #[test]
    fn a_program_started_without_scripted_input_left_is_not_waited_for() {
        // Nothing to play: the headless runner ends with its first program,
        // as before (a program left running is not waited for).
        let (ctx, _) = parent(|_, _| 0);
        ctx.shared.borrow_mut().pid = 1;
        ctx.shared.borrow_mut().gui.script = Some(Default::default());
        let mut child = prepare(&ctx, b"C:\\CHILD.EXE", b"", b"", LaunchOptions::default(), false);
        assert!(!kobj::with(|k| k.script_holders.contains(&child.pid)));
        // A helper takes no input, so it holds none either.
        ctx.shared.borrow_mut().gui.script = Some(["t 5"].map(String::from).into());
        let mut helper = prepare(&ctx, b"C:\\CHILD.EXE", b"", b"", LaunchOptions::default(), true);
        assert!(!kobj::with(|k| k.script_holders.contains(&helper.pid)));
        ended(&child.state(), 0);
        ended(&helper.state(), 0);
    }

    #[test]
    fn scripted_input_goes_to_the_family_member_whose_window_is_the_foreground_one() {
        // #134: WiX Burn's user interface (0x100) starts its elevated
        // engine (0x200), which is lent the script but shows no window: the
        // next key goes back to the user interface, whose window is the
        // foreground one.
        use crate::win32::kobj::{Kernel, Process};
        let mut k = Kernel::default();
        for (pid, parent) in [(0x100, 1), (0x200, 0x100), (0x300, 0)] {
            k.processes.insert(pid, Process { exit: None, suspended: false, parent, terminated: false, image: String::new(), released: false });
        }
        k.set_foreground(0x100, 0x1010);
        assert_eq!(script_destination(&k, 0x200, "kd 0x12"), Some(0x100));
        assert_eq!(script_destination(&k, 0x200, "m 10 20"), Some(0x100));
        // Waits, screenshots and the like stay where they are.
        assert_eq!(script_destination(&k, 0x200, "t 150"), None);
        assert_eq!(script_destination(&k, 0x200, "s shot.ppm"), None);
        // The one with the foreground keeps it.
        assert_eq!(script_destination(&k, 0x100, "k 65 a"), None);
        // A setup program's child that shows its wizard (it may take the
        // foreground: its parent had it) gets the parent's keys.
        assert!(k.take_foreground(0x200, 0x2010));
        assert_eq!(script_destination(&k, 0x100, "k 13"), Some(0x200));
        // Not to a process of another family, nor while no window has the
        // foreground, nor to one that ended.
        k.set_foreground(0x300, 0x3010);
        assert_eq!(script_destination(&k, 0x100, "k 13"), None);
        k.set_foreground(0x200, 0);
        assert_eq!(script_destination(&k, 0x100, "k 13"), None);
        k.set_foreground(0x200, 0x2010);
        k.processes.get_mut(&0x200).unwrap().exit = Some(0);
        assert_eq!(script_destination(&k, 0x100, "k 13"), None);
    }

    #[test]
    fn a_script_handed_over_goes_on_where_it_stopped_and_comes_back() {
        let (ctx, _) = parent(|_, _| 0);
        let wait = std::time::Instant::now() + std::time::Duration::from_secs(60);
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.script = Some(["t 150", "k 13"].map(String::from).into());
            shared.gui.script_until = Some(wait);
        }
        let mut child = prepare(&ctx, b"C:\\CHILD.EXE", b"", b"", LaunchOptions::default(), false);
        let child_pid = child.pid;
        let state = child.state();
        let child_ctx = ApiContext { shared: state.clone(), ..ApiContext::default() };
        assert!(reclaim(&state));
        // The child hands it back to its parent (with "kd 0x12" first).
        let parent_pid = ctx.shared.borrow().pid;
        hand_over(&child_ctx, parent_pid, String::from("kd 0x12"));
        assert!(state.borrow().gui.script_lent);
        assert!(reclaim_script(&ctx));
        let shared = ctx.shared.borrow();
        assert_eq!(shared.gui.script, Some(["kd 0x12", "t 150", "k 13"].map(String::from).into()));
        assert_eq!(shared.gui.script_until, Some(wait));
        assert!(!shared.gui.script_lent);
        drop(shared);
        // The child ends with nothing: the parent's script stays as it is.
        ended(&state, 0);
        assert!(reclaim_script(&ctx));
        assert_eq!(ctx.shared.borrow().gui.script.as_ref().map(|s| s.len()), Some(3));
        assert_eq!(ctx.shared.borrow().gui.script_until, Some(wait));
        let _ = child_pid;
    }

    #[test]
    fn a_program_whose_window_is_the_foreground_one_takes_back_what_a_child_never_took_up() {
        // #134: WiX Burn's user interface starts its elevated engine, which
        // is lent the script but never looks for input (its message window
        // is 0 x 0 and its first thread waits on a pipe). The user
        // interface's window is the foreground one: it takes the script
        // back and goes on.
        let (ctx, _) = parent(|_, _| 0);
        let me = ctx.shared.borrow().pid;
        ctx.shared.borrow_mut().gui.script = Some(["k 67 c"].map(String::from).into());
        let mut child = prepare(&ctx, b"C:\\CHILD.EXE", b"", b"", LaunchOptions::default(), false);
        let child_state = child.state();
        // Not while another window has the foreground.
        kobj::with(|k| k.set_foreground(0, 0));
        assert!(!take_back_unclaimed(&ctx));
        kobj::with(|k| k.set_foreground(me, 0x1010));
        assert!(take_back_unclaimed(&ctx));
        assert_eq!(ctx.shared.borrow().gui.script, Some(["k 67 c"].map(String::from).into()));
        assert!(!ctx.shared.borrow().gui.script_lent);
        // The child finds nothing when it looks, and gives nothing back.
        assert!(!reclaim(&child_state));
        ended(&child_state, 0);
        assert!(reclaim_script(&ctx));
        assert_eq!(ctx.shared.borrow().gui.script.as_ref().map(|s| s.len()), Some(1));
    }

    #[test]
    fn a_child_lent_an_empty_script_answers_its_message_box_at_once() {
        // #142: the headless runner had no input to give (no OTW_INPUT).
        // Firefox's stub installer, started by its self-extractor, was
        // still lent that empty script when it put up "Firefox couldn't
        // be installed": its message loop only peeks and waits alertably,
        // so it never took the script up, and the box waited for input
        // forever. A box looks for input: it takes the script up, finds
        // nothing, and is answered with its first button.
        let (ctx, mut memory) = parent(|_, _| 0);
        ctx.shared.borrow_mut().gui.script = Some(VecDeque::new());
        let mut child = prepare(&ctx, b"C:\\CHILD.EXE", b"", b"", LaunchOptions::default(), false);
        let child_ctx = ApiContext { shared: child.state(), ..ApiContext::default() };
        assert!(child_ctx.shared.borrow().gui.script_lent);
        assert!(!crate::win32::user::interactive(&child_ctx, &memory));
        assert!(!child_ctx.shared.borrow().gui.script_lent);
        // MB_OKCANCEL | MB_ICONSTOP: OK.
        assert_eq!(crate::win32::controls::message_box(&child_ctx, &mut memory, 0, b"It looks like Firefox couldn't be installed.", b"Firefox Installer", 0x11), 1);
    }

    #[test]
    fn a_child_lent_a_script_with_input_shows_its_box_to_it() {
        let (ctx, memory) = parent(|_, _| 0);
        ctx.shared.borrow_mut().gui.script = Some(["k 13"].map(String::from).into());
        let mut child = prepare(&ctx, b"C:\\CHILD.EXE", b"", b"", LaunchOptions::default(), false);
        let child_ctx = ApiContext { shared: child.state(), ..ApiContext::default() };
        assert!(crate::win32::user::interactive(&child_ctx, &memory));
        assert_eq!(child_ctx.shared.borrow().gui.script, Some(["k 13"].map(String::from).into()));
    }

    #[test]
    fn a_script_given_back_to_a_program_that_then_ends_goes_on_to_its_parent() {
        // The parent waits for a child that waits for its own: the
        // grandchild gives the input back to the child, which ends at once
        // (without looking for input); the input goes on to the parent.
        let (ctx, _) = parent(|_, _| 0);
        ctx.shared.borrow_mut().gui.script = Some(["a"].map(String::from).into());
        let mut child = prepare(&ctx, b"C:\\CHILD.EXE", b"", b"", LaunchOptions::default(), false);
        let child_ctx = ApiContext { shared: child.state(), ..ApiContext::default() };
        let mut grandchild = prepare(&child_ctx, b"C:\\CHILD.EXE", b"", b"", LaunchOptions::default(), false);
        let grandchild_state = grandchild.state();
        ended(&grandchild_state, 0);
        ended(&child_ctx.shared, 0);
        assert!(reclaim_script(&ctx));
        assert_eq!(ctx.shared.borrow().gui.script, Some(["a"].map(String::from).into()));
    }

    #[test]
    fn a_script_given_back_by_an_orphan_goes_to_the_nearest_running_ancestor() {
        let (first, second, third) = kobj::with(|k| {
            let first = k.new_pid(0, false);
            let second = k.new_pid(first, false);
            let third = k.new_pid(second, false);
            (first, second, third)
        });
        kobj::with(|k| {
            k.end(second, 0);
            k.give_back_script(third, Script { commands: ["x".to_string()].into(), wait: 0, until: None });
        });
        let script = kobj::with(|k| k.scripts.remove(&first)).expect("the first has it");
        assert_eq!(script.commands, VecDeque::from(["x".to_string()]));
        assert!(kobj::with(|k| k.scripts.remove(&second)).is_none());
    }

    #[test]
    fn a_child_of_a_job_reports_its_end_to_the_jobs_port() {
        let (ctx, mut memory) = parent(|_, _| 3);
        let me = ctx.shared.borrow().pid;
        let (job, port) = kobj::with(|k| (k.new_job(me), 0x77));
        kobj::with(|k| k.job(me, job).unwrap().port = Some((me, port, 0x55)));
        let (process, _) = create_process(&ctx, &mut memory, false, 4, None);
        let pid = crate::win32::sync::process_id(&ctx, process).unwrap();
        kobj::with(|k| k.assign(me, job, pid));
        assert_eq!(call(&ctx, &mut memory, "ResumeThread", &[process]), 1);
        // (Not waited for through the API: the wait takes the packets in
        // for the port.)
        while kobj::exit_code(pid).is_none() {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let packets = kobj::take_packets(me);
        assert!(packets.contains(&(port, kobj::JOB_MSG_NEW_PROCESS, 0x55, pid as u64)));
        assert!(packets.contains(&(port, kobj::JOB_MSG_EXIT_PROCESS, 0x55, pid as u64)));
        assert!(packets.contains(&(port, kobj::JOB_MSG_ACTIVE_PROCESS_ZERO, 0x55, 0)));
    }

    /// #511: the built-in programs in SysWOW64 are WOW64 ones (subsystem
    /// version 6.0: told 64-bit Windows 10, with the file system
    /// redirector); the same programs elsewhere stay as they were.
    #[test]
    fn syswow64s_built_in_programs_are_wow64_ones() {
        assert!(in_syswow64(b"C:\\WINDOWS\\SysWOW64\\cmd.exe"));
        assert!(in_syswow64(b"c:\\windows\\syswow64\\CMD.EXE"));
        assert!(!in_syswow64(b"C:\\WINDOWS\\SysWOW64\\sub\\cmd.exe"));
        assert!(!in_syswow64(b"C:\\WINDOWS\\SysWOW64x\\cmd.exe"));
        assert!(!in_syswow64(b"C:\\WINDOWS\\SYSTEM\\cmd.exe"));
        for file in crate::win32::crt::WOW64_BUILTINS {
            // (Started by a program for Windows NT: SysWOW64's stays 32-bit.)
            let wow64 = builtin_program_for(format!("C:\\WINDOWS\\SysWOW64\\{file}").as_bytes(), file.as_bytes(), b"C:\\", true).unwrap();
            let native = builtin_program_for(format!("C:\\WINDOWS\\SYSTEM\\{file}").as_bytes(), file.as_bytes(), b"C:\\", false).unwrap();
            assert_eq!(native, builtin_program(file).unwrap(), "{file}");
            let (wow64, native) = (crate::kernel::pe::PeImage::parse(wow64).unwrap(), crate::kernel::pe::PeImage::parse(native).unwrap());
            assert!(!wow64.is64 && !native.is64, "{file}");
            assert!(crate::win32::unicode::needs_nt(&wow64), "{file}");
            assert!(!crate::win32::unicode::needs_nt(&native), "{file}");
            // The same program: subsystem and entry.
            assert_eq!(wow64.subsystem(), native.subsystem(), "{file}");
        }
        // An image that is not an i386 one stays as it is.
        let x64 = stub_program_x64_for("OTW_RegSvr32", 2);
        assert_eq!(as_wow64_program(x64.clone()), x64);
    }

    /// regsvr32 is as wide as the DLL it is given: a 64-bit DLL, by a
    /// relative or full path, gets the x86-64 stub; a 32-bit one (or none
    /// found) the 32-bit stub; other built-in programs stay 32-bit.
    #[test]
    fn regsvr32_is_as_wide_as_its_dll() {
        let root = crate::win32::crt::TestDir::drive("regsvr32-width").kept();
        std::fs::create_dir_all(root.join("App")).unwrap();
        std::fs::write(root.join("App/WIDE.DLL"), stub_program_x64_for("OTW_Nothing", 2)).unwrap();
        std::fs::write(root.join("App/NARROW.DLL"), stub_program("OTW_Nothing")).unwrap();
        let x64 = stub_program_x64_for("OTW_RegSvr32", 2);
        assert_eq!(headers_are_64bit(&x64), Some(true));
        assert_eq!(&x64[0x44..0x46], &0x8664u16.to_le_bytes());
        for by_nt in [false, true] {
            let wide = builtin_program_for(b"REGSVR32.EXE", br#"regsvr32.exe /s "C:\App\WIDE.DLL""#, b"C:\\", by_nt).unwrap();
            assert_eq!(wide, x64);
            assert!(builtin_is64(b"regsvr32.exe", b"regsvr32 /s WIDE.DLL", b"C:\\App", by_nt));
            assert!(!builtin_is64(b"REGSVR32.EXE", b"regsvr32 /s NARROW.DLL", b"C:\\App", by_nt));
            assert!(!builtin_is64(b"REGSVR32.EXE", b"regsvr32 /s MISSING.DLL", b"C:\\App", by_nt));
            assert_eq!(builtin_program_for(b"REGSVR32.EXE", b"regsvr32 NARROW.DLL", b"C:\\App", by_nt), builtin_program("REGSVR32.EXE"));
        }
        // SysWOW64's (#511): the 32-bit kind a 32-bit program under WOW64
        // starts, for a 32-bit DLL; still the 64-bit one for a 64-bit DLL.
        let wow64 = b"C:\\WINDOWS\\SysWOW64\\regsvr32.exe";
        assert_eq!(builtin_program_for(wow64, b"regsvr32 WIDE.DLL", b"C:\\App", true).unwrap(), x64);
        let narrow = builtin_program_for(wow64, b"regsvr32 NARROW.DLL", b"C:\\App", true).unwrap();
        assert_eq!(narrow, as_wow64_program(builtin_program("REGSVR32.EXE").unwrap()));
        assert!(!builtin_is64(b"SC.EXE", b"sc query WIDE.DLL", b"C:\\App", true));
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(root);
    }

    /// #535: cmd, rundll32 and msiexec in SYSTEM (64-bit Windows'
    /// System32) are x86-64 programs for a caller for Windows NT, with
    /// their own functions and subsystems (cmd a console program); for a
    /// Windows 95 caller the 32-bit kind; in SysWOW64 always the WOW64
    /// one. Others (sc, conhost) stay 32-bit.
    #[test]
    fn system32s_cmd_rundll32_and_msiexec_are_64_bit_for_a_caller_for_nt() {
        for (file, function, subsystem) in [("cmd.exe", "OTW_Cmd", 3), ("RUNDLL32.EXE", "OTW_RunDll32", 2), ("msiexec.exe", "OTW_MsiExec", 2)] {
            let system = format!("C:\\WINDOWS\\SYSTEM\\{file}");
            let x64 = builtin_program_for(system.as_bytes(), file.as_bytes(), b"C:\\", true).unwrap();
            assert_eq!(x64, stub_program_x64_for(function, subsystem), "{file}");
            let image = crate::kernel::pe::PeImage::parse(x64).unwrap();
            assert!(image.is64, "{file}");
            assert_eq!(image.subsystem(), subsystem, "{file}");
            assert_eq!(image.imports[0].names[0].as_str(), Some(function), "{file}");
            assert!(builtin_is64(system.as_bytes(), b"", b"C:\\", true));
            assert_eq!(probe(system.as_bytes(), false, file.as_bytes(), b"C:\\", true).is64, Ok(true));
            // A Windows 95 caller.
            assert_eq!(builtin_program_for(system.as_bytes(), file.as_bytes(), b"C:\\", false), builtin_program(file));
            assert!(!builtin_is64(system.as_bytes(), b"", b"C:\\", false));
            // SysWOW64's.
            let wow64 = format!("C:\\WINDOWS\\SysWOW64\\{file}");
            assert!(!builtin_is64(wow64.as_bytes(), b"", b"C:\\", true));
            assert_eq!(builtin_program_for(wow64.as_bytes(), file.as_bytes(), b"C:\\", true), builtin_program(file).map(as_wow64_program));
        }
        for file in ["SC.EXE", "CONHOST.EXE", "SERVICES.EXE"] {
            assert!(!builtin_is64(format!("C:\\WINDOWS\\SYSTEM\\{file}").as_bytes(), b"", b"C:\\", true), "{file}");
        }
    }

    /// #660: Windows Installer's custom action server (`msiexec
    /// -Embedding`) is as wide as its folder says, whoever starts it:
    /// System32's (OTW's SYSTEM) a 64-bit process also for a Windows 95
    /// msiexec, SysWOW64's a WOW64 one also for a 64-bit msiexec.
    #[test]
    fn the_custom_action_servers_width_is_its_folders() {
        let line = |folder: &str| format!("\"C:\\WINDOWS\\{folder}\\msiexec.exe\" -Embedding 3 \"C:\\WINDOWS\\TEMP\\MSI1.tmp\" Entry");
        assert!(is_custom_action_server(line("SYSTEM").as_bytes()));
        assert!(is_custom_action_server(b"msiexec.exe -embedding 3 a b"));
        assert!(!is_custom_action_server(b"msiexec.exe /i -Embedding.msi"));
        assert!(!is_custom_action_server(b"-Embedding"));
        for by_nt in [false, true] {
            let system = line("SYSTEM");
            assert!(builtin_is64(b"C:\\WINDOWS\\SYSTEM\\msiexec.exe", system.as_bytes(), b"C:\\", by_nt), "by NT {by_nt}");
            let program = builtin_program_for(b"C:\\WINDOWS\\SYSTEM\\msiexec.exe", system.as_bytes(), b"C:\\", by_nt).unwrap();
            assert_eq!(program, stub_program_x64_for("OTW_MsiExec", 2));
            let wow64 = line("SysWOW64");
            assert!(!builtin_is64(b"C:\\WINDOWS\\SysWOW64\\msiexec.exe", wow64.as_bytes(), b"C:\\", by_nt));
            let program = builtin_program_for(b"C:\\WINDOWS\\SysWOW64\\msiexec.exe", wow64.as_bytes(), b"C:\\", by_nt).unwrap();
            assert_eq!(program, as_wow64_program(builtin_program("MSIEXEC.EXE").unwrap()));
        }
        // Another built-in program is not one.
        assert!(!builtin_is64(b"C:\\WINDOWS\\SYSTEM\\cmd.exe", b"cmd -Embedding 3 a b", b"C:\\", false));
    }

    /// #689: the 32-bit rundll32 and regsvr32 a Windows 95 program (or the
    /// shell) starts are NT's, under WOW64, when the DLL they are given is
    /// a 32-bit one built for Windows NT: told Windows 10, the 32-bit
    /// registry view, NT's environment. A Windows 95 DLL's (or one not
    /// found, or a 64-bit one's) stay as they were.
    #[test]
    fn rundll32_and_regsvr32_given_a_dll_for_windows_nt_run_as_windows_nt_s() {
        let root = crate::win32::crt::TestDir::drive("builtin-nt-dll").kept();
        std::fs::create_dir_all(root.join("App")).unwrap();
        let nt = as_wow64_program(stub_program("OTW_Nothing"));
        assert!(crate::win32::unicode::needs_nt(&crate::kernel::pe::PeImage::parse(nt.clone()).unwrap()));
        std::fs::write(root.join("App/NT.DLL"), &nt).unwrap();
        std::fs::write(root.join("App/OLD.DLL"), stub_program("OTW_Nothing")).unwrap();
        std::fs::write(root.join("App/WIDE.DLL"), stub_program_x64_for("OTW_Nothing", 2)).unwrap();
        let rundll32 = as_wow64_program(builtin_program("RUNDLL32.EXE").unwrap());
        let regsvr32 = as_wow64_program(builtin_program("REGSVR32.EXE").unwrap());
        for path in [b"C:\\WINDOWS\\SYSTEM\\RUNDLL32.EXE".as_slice(), b"RUNDLL32.EXE", b"C:\\WINDOWS\\SYSTEM32\\rundll32.exe"] {
            assert_eq!(builtin_program_for(path, b"rundll32 NT.DLL,Entry", b"C:\\App", false).as_ref(), Some(&rundll32));
            assert_eq!(builtin_program_for(path, br#"rundll32.exe "C:\App\NT.DLL",Entry a b"#, b"C:\\", false).as_ref(), Some(&rundll32));
            assert_eq!(builtin_program_for(path, b"rundll32 OLD.DLL,Entry", b"C:\\App", false), builtin_program("RUNDLL32.EXE"));
            assert_eq!(builtin_program_for(path, b"rundll32 shell32.dll,Control_RunDLL", b"C:\\App", false), builtin_program("RUNDLL32.EXE"));
        }
        assert_eq!(builtin_program_for(b"REGSVR32.EXE", br#"regsvr32 /s "C:\App\NT.DLL""#, b"C:\\", false).as_ref(), Some(&regsvr32));
        assert_eq!(builtin_program_for(b"REGSVR32.EXE", b"regsvr32 /s OLD.DLL NT.DLL", b"C:\\App", true).as_ref(), Some(&regsvr32), "one of them");
        assert_eq!(builtin_program_for(b"REGSVR32.EXE", b"regsvr32 /s OLD.DLL", b"C:\\App", false), builtin_program("REGSVR32.EXE"));
        assert_eq!(builtin_program_for(b"REGSVR32.EXE", b"regsvr32 /s MISSING.DLL", b"C:\\App", false), builtin_program("REGSVR32.EXE"));
        // A 64-bit DLL still gets the 64-bit one.
        assert_eq!(builtin_program_for(b"REGSVR32.EXE", b"regsvr32 WIDE.DLL", b"C:\\App", false), Some(stub_program_x64_for("OTW_RegSvr32", 2)));
        // Other built-in programs are not looked into.
        assert_eq!(builtin_program_for(b"C:\\WINDOWS\\SYSTEM\\cmd.exe", b"cmd /c NT.DLL", b"C:\\App", false), builtin_program("CMD.EXE"));
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(root);
    }

    /// #535: System32's rundll32 is as wide as the DLL it is given: a
    /// 32-bit one goes to SysWOW64's (a WOW64 process), as on Windows; a
    /// 64-bit one, or one not found (a system DLL OTW provides), to the
    /// 64-bit one.
    #[test]
    fn system32s_rundll32_is_as_wide_as_its_dll() {
        let root = crate::win32::crt::TestDir::drive("rundll32-width").kept();
        std::fs::create_dir_all(root.join("App")).unwrap();
        std::fs::write(root.join("App/WIDE.DLL"), stub_program_x64_for("OTW_Nothing", 2)).unwrap();
        std::fs::write(root.join("App/NARROW.DLL"), stub_program("OTW_Nothing")).unwrap();
        let rundll32 = b"C:\\WINDOWS\\SYSTEM\\rundll32.exe";
        assert_eq!(rundll32_dll(r#""C:\WINDOWS\SYSTEM\rundll32.exe" "C:\App\A B.dll",Entry x"#).as_deref(), Some("C:\\App\\A B.dll"));
        assert_eq!(rundll32_dll("rundll32 shell32.dll,Control_RunDLL desk.cpl").as_deref(), Some("shell32.dll"));
        assert_eq!(rundll32_dll("rundll32"), None);
        assert!(builtin_is64(rundll32, br#"rundll32 "C:\App\WIDE.DLL",Entry"#, b"C:\\", true));
        assert!(builtin_is64(rundll32, b"rundll32 WIDE.DLL,Entry", b"C:\\App", true));
        assert!(builtin_is64(rundll32, b"rundll32 shell32.dll,Control_RunDLL", b"C:\\App", true));
        assert!(!builtin_is64(rundll32, b"rundll32 NARROW.DLL,Entry", b"C:\\App", true));
        let narrow = builtin_program_for(rundll32, b"rundll32 NARROW.DLL,Entry", b"C:\\App", true).unwrap();
        assert_eq!(narrow, as_wow64_program(builtin_program("RUNDLL32.EXE").unwrap()));
        assert!(crate::win32::unicode::needs_nt(&crate::kernel::pe::PeImage::parse(narrow).unwrap()));
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(root);
    }
}
