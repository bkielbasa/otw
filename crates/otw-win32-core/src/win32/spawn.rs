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

use crate::win32::{kobj, program_file, security::Token, ApiContext, LaunchOptions, SharedState};

#[path = "spawn_std.rs"]
mod standard;
use standard::std_handle_for;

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

/// A new run of the headless runner: its first program (process
/// [`first_program`](crate::win32::tid::first_program), "process 1" below,
/// as the last run's was) starts with none of the scripted input the last
/// run's programs gave back to process 1 (#383: a test that runs one
/// installer after another in one process).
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
    let first = crate::win32::tid::first_program();
    k.scripts.remove(&first);
    k.script_givers.remove(&first);
    k.note_script(first, false);
    for(&pid, process) in k.processes.iter_mut() {
        if pid != first && process.parent == first {
            process.parent = 0;
        }
    }
    k.set_foreground(0, 0);
    // (Nothing held on the keyboard from the last run's script, #2104.)
    crate::win32::keystate::held::run_starts();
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
        .filter(|&(&pid, p)| {
            let first = crate::win32::tid::first_program();
            pid != first && p.exit.is_none() && crate::win32::foreground::descends(k, pid, first)
        })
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

/// The headless runner's program `pid` (`otw-vm --run`'s, process 1)
/// ended with `code`: what the rest of the system keeps of it goes, as
/// for any process that ends ([`ended_pid`]): its handles close, so the
/// other end of a pipe it held reads as broken, and a handle to it is
/// signalled with its exit code. Its children outlive it and see that.
/// Firefox's browser runs as process 1 once its launcher process is off;
/// its crash helper (crashhelper.exe) waits on a pipe to it and ends when
/// that breaks. Kept open, the helper waited for ever and the run never
/// ended (#1786).
pub fn top_program_ended(pid: u32, code: u32) {
    // (Process 1 has no entry of its own: one is made, to end.)
    kobj::with(|k| {
        k.processes.entry(pid).or_default();
    });
    ended_pid(pid, code, None);
}

/// [`top_program_ended`] for a first program whose state is still at hand
/// (`shared`, let go here): the scripted input it has, handed back to it
/// by a program it started, goes on to one with windows (#2309).
pub fn runner_program_ended(shared: Rc<RefCell<SharedState>>, code: u32) {
    reclaim(&shared);
    let pid = shared.borrow().pid;
    let script = take_script(&mut shared.borrow_mut()).filter(Script::has_input);
    drop(shared);
    if let Some(script) = script {
        kobj::with(|k| {
            k.processes.entry(pid).or_default();
            k.give_back_script(pid, script);
        });
    }
    top_program_ended(pid, code);
}

/// What `state` has of the scripted input, taken out of it.
fn take_script(state: &mut SharedState) -> Option<Script> {
    Some(Script {
        commands: state.gui.script.take()?,
        wait: std::mem::take(&mut state.gui.script_wait),
        until: state.gui.script_until.take(),
    })
}

/// The process that started `pid`, as NtQueryInformationProcess's basic
/// information gives it (InheritedFromUniqueProcessId), 0 for one no
/// program started; `None` when OTW does not know the process. Firefox's
/// browser opens it at once to know its own launcher started it; with 0
/// it turned its launcher process off for good (#1786).
pub fn parent_of(pid: u32) -> Option<u32> {
    kobj::with(|k| k.processes.get(&pid).map(|process| process.parent))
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
        let running = kobj::with(|k| k.descendants_running(crate::win32::tid::first_program()));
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
    /// Which of them are none (NULL, #1224).
    std_none: [bool; 3],
    /// Its parent's standard handles duplicated (a console program's only).
    std_handles_duplicated: bool,
    /// STARTF_USESTDHANDLES gave them.
    std_given: bool,
    /// STARTF_USESHOWWINDOW's show command (#1829).
    startup_show: Option<u16>,
    /// The shortcut it starts from (STARTF_TITLEISLINKNAME, #1845).
    startup_link: Option<String>,
    /// STARTUPINFO's lpReserved2 bytes: its parent's C runtime
    /// descriptors (#2145).
    startup_crt_block: Option<Vec<u8>>,
    /// Its parent's SetDllDirectory folder (#2145).
    dll_directory: Option<Vec<u16>>,
    /// Its parent's open files it inherits (those marked inheritable, or
    /// listed), kept by number (WiX's Burn passes its own file, opened
    /// inheritable, to the copy of itself it starts as
    /// `-burn.filehandle.*`), and the parent's next handle number.
    files: Vec<(u32, crate::win32::SharedFile, Vec<u8>)>,
    /// The access of those of them given one (#1400).
    file_access: Vec<(u32, u32)>,
    /// Its parent's files' mappings it gets, by number, with their access
    /// (#1400: `xp::give_mapping`).
    mappings: Vec<(u32, kobj::Object, u32)>,
    /// Its parent's leaves' objects it inherits (its sockets, #1551), by
    /// number: its own leaves take them in as it is made.
    leaves: Vec<(u32, &'static str, kobj::LeafObject)>,
    /// Its parent's NUL devices it gets, by number, with their path.
    null_devices: Vec<(u32, Vec<u8>)>,
    /// Its parent's highest kernel handle value: its own begin above it,
    /// above every handle it inherits (#1466).
    kernel_frontier: u32,
    /// The events, mutexes and semaphores it inherited: by the numbers
    /// they have in its parent, which are below `kobj::FIRST_HANDLE` (the
    /// parent made them its own first, #296), so the child knows them as
    /// shared from the start.
    sync_handles: Vec<u32>,
    /// The process and thread handles it inherited, by their numbers in
    /// its parent, as it sees them (#299), each with the access its
    /// parent's had (#1380).
    objects: Vec<(u32, crate::win32::sync::Object, u32)>,
    /// Its own handles that stay inheritable (to its children in turn).
    own_inheritable: Vec<u32>,
    /// The clipboard of its parent's session, which it shares.
    clipboard: crate::win32::clipboard::SystemClipboard,
    /// Its parent is a program for Windows NT (`SharedState::started_by_nt`).
    started_by_nt: bool,
    /// A service's, or started by one (`dlls::StartQuestions`, #2969).
    unattended: bool,
    /// Its parent's SEM_FAILCRITICALERRORS.
    error_mode: u32,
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
    let head = program_file::head(&host).map_err(|error| error.to_string())?;
    headers_are_64bit(&head).ok_or_else(|| "invalid PE image: no PE header".to_string())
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
    /// The error CreateProcess fails with: the stack its header asks for
    /// fits no address space (#2587), it can only run at an address no
    /// image can be at (#2652), an assembly its manifest depends on is not
    /// there (#2653), or there is no memory for its file or its image
    /// ([`NO_MEMORY`], #2853).
    pub refused: Option<u32>,
}

/// ERROR_NOT_ENOUGH_MEMORY.
pub const NO_MEMORY: u32 = 8;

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
        return Probe { is64: Ok(builtin_is64(path, command_line, directory, by_nt)), elevation, refused: None };
    }
    let Some(host) = host else {
        return Probe { is64: Err("not on a drive".to_string()), elevation: None, refused: None };
    };
    let unread = |error: program_file::Unread| {
        let refused = (error == program_file::Unread::NoMemory).then_some(NO_MEMORY);
        Probe { is64: Err(error.to_string()), elevation: None, refused }
    };
    let head = match program_file::head(&host) {
        Ok(head) => head,
        Err(error) => return unread(error),
    };
    // (Not its bytes: 240 MiB of an Electron program, #2853.)
    let image = match program_file::image(&host) {
        Ok(image) => Ok(image),
        Err(program_file::Unread::Image(error)) => Err(error),
        Err(error) => return unread(error),
    };
    let is64 = headers_are_64bit(&head).ok_or_else(|| "invalid PE image: no PE header".to_string());
    let refused = is64.as_ref().ok().and_then(|&is64| crate::kernel::stack::Header::of(&head)?.refused(is64));
    let refused = refused.or_else(|| crate::win32::sxs::refused(image.as_ref().ok()?, *is64.as_ref().ok()?, &host));
    let refused = refused.or_else(|| crate::kernel::link_base::refused(&image));
    // (Its process reads the file as this did, and lays the image out: known
    // here, the call fails instead of the process ending as it starts. One
    // read in parts is never laid out whole.)
    let refused = refused.or_else(|| {
        let whole = image.as_ref().ok().filter(|image| image.parts.is_none())?;
        (!crate::kernel::sized::has_room(whole.size_of_image as usize)).then_some(NO_MEMORY)
    });
    let elevation = image.ok().filter(|_| elevation).map(|image| crate::win32::security::elevation::Program::of(&name, &image));
    Probe { is64, elevation, refused }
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
/// one, a 32-bit x86 one and an x64 one, which the x86 interpreter runs
/// (#1323, #1338), on x64 an ARM64 one. None when it runs, or is no PE
/// program.
pub fn other_machine(bytes: &[u8], cpu: Cpu) -> Option<u16> {
    let machine = pe_machine(bytes)?;
    let is64 = headers_are_64bit(bytes)?;
    let arm64 = machine == crate::kernel::pe::IMAGE_FILE_MACHINE_ARM64 && is64;
    let x86 = machine == crate::kernel::pe::IMAGE_FILE_MACHINE_I386 && !is64;
    let x64 = machine == crate::kernel::pe::IMAGE_FILE_MACHINE_AMD64 && is64;
    match cpu {
        Cpu::Arm64 => (!arm64 && !x86 && !x64).then_some(machine),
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
    text.push_str(" Look for a version of it made for this computer.");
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
/// a file, a file's mapping (#1400), or a process, thread or other object
/// of `sync`.
pub fn is_own(ctx: &ApiContext, handle: u32) -> bool {
    let shared = ctx.shared.borrow();
    shared.files.contains_key(&handle) || shared.file_paths.contains_key(&handle) || shared.file_mappings.contains_key(&handle) || shared.sync.objects.contains_key(&handle)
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
    // (Read before the kernel's lock: what WaitForInputIdle asks, #1786.)
    let gui = crate::win32::procs::input_idle::program_is_gui(path);
    let (pid, sync_handles) = kobj::with(|k| {
        let pid = k.new_pid(parent_pid, options.suspended);
        if let Some(process) = k.processes.get_mut(&pid) {
            process.image = String::from_utf8_lossy(path.rsplit(|&b| b == b'\\').next().unwrap_or(path)).into_owned();
            process.gui = gui;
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
    // The object directories and links among them are held by the child
    // too (#2369).
    crate::win32::ntnames::inherited(parent, pid, &sync_handles);
    // The priority class its flags name (#1853).
    crate::win32::procs::priority::created(pid, options.creation_flags);
    // Its parent's processors (#2588).
    crate::win32::procs::affinity::inherited(parent_pid, pid);
    // Its standard handles (`std1209.c`, #1209): the values STARTUPINFO
    // names, or else its parent's, when it inherits handles (each the
    // child's only if it inherited it); none when it does not, and none
    // of its parent's in a console of its own or none (it gets the
    // console's). A console program that inherits nothing gets its
    // parent's own standard handles duplicated (a window program does
    // not: `console_base::process_starting`). NULL, given or its parent's, is
    // none (`std_none`), not the console's, even in its parent's console;
    // a console it gets at its start fills those (#1224).
    const CONSOLE_FLAGS: u32 = 0x8 | 0x10 | 0x0800_0000; // DETACHED_PROCESS, CREATE_NEW_CONSOLE, CREATE_NO_WINDOW
    let duplicated = options.std_handles.is_none() && !options.inherit && options.creation_flags & CONSOLE_FLAGS == 0;
    let wanted = match options.std_handles {
        Some(handles) if options.inherit => handles,
        None if options.creation_flags & CONSOLE_FLAGS != 0 => [0; 3],
        None if options.inherit || duplicated => {
            let parent = parent.shared.borrow();
            [0, 1, 2].map(|index| parent.std_value(index))
        }
        _ => [0; 3],
    };
    let std_none = wanted.map(|handle| handle == 0);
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
    let std_handles = wanted.map(|handle| if handle == 0 { 0 } else { std_handle_for(parent, parent_pid, pid, handle, duplicated) });
    // What it gets of a console.
    crate::win32::dlls::registry::console().child_created(parent_pid, pid, options.creation_flags, options.hidden, options.title.clone());
    // What it may of the foreground, by who started it (#3081).
    crate::win32::foreground::process_started(parent_pid, pid);
    if let Some(hpcon) = options.pseudo_console {
        crate::win32::dlls::registry::console().child_in_pseudo_console(pid, hpcon);
    }
    // (A service takes none of the caller's scripted input.)
    let lent = !helper && !options.service;
    if lent {
        // What a program it started before gave back comes first.
        reclaim_script(parent);
    }
    // Its parent's process and thread handles (#299), with their access
    // (#1380; the handles to objects of `kobj` took theirs along there).
    let objects: Vec<(u32, crate::win32::sync::Object, u32)> = own
        .iter()
        .filter_map(|&handle| Some((handle, crate::win32::sync::handed_down(parent, handle)?, crate::win32::sync::access::of(parent, handle))))
        .collect();
    // Its parent's files' mappings (#1400), at their numbers, with their
    // access.
    let mappings: Vec<(u32, kobj::Object, u32)> = own
        .iter()
        .filter_map(|&handle| {
            use crate::win32::sync::access;
            Some((handle, crate::win32::xp::give_mapping(parent, handle)?, access::of_kind(parent, access::Kind::Section, handle)))
        })
        .collect();
    // Its parent's leaves' objects it inherits (its inheritable sockets,
    // #1551), at their numbers: those listed, when there is a list.
    let leaves: Vec<(u32, &'static str, kobj::LeafObject)> = if options.inherit {
        crate::win32::dlls::registry::inheritable(parent)
            .into_iter()
            .filter(|handle| options.handles.as_ref().is_none_or(|listed| listed.contains(handle)))
            .filter_map(|handle| crate::win32::dlls::registry::share(parent, handle).map(|(kind, object)| (handle, kind, object)))
            .collect()
    } else {
        Vec::new()
    };
    // The NUL devices it inherits, and those among its parent's standard
    // handles duplicated for it (by the same number).
    let null_devices: Vec<(u32, u32, Vec<u8>)> = own
        .iter()
        .map(|&handle| (handle, handle))
        .chain(wanted.into_iter().zip(std_handles).filter(|_| duplicated))
        .filter(|&(handle, _)| handle != 0 && crate::win32::crt::is_null_handle(parent, handle))
        .filter_map(|(handle, theirs)| Some((handle, theirs, crate::win32::crt::null_device_record(parent, handle)?)))
        .collect();
    // Its parent's DLL directory (a service's is the service control
    // manager's: none).
    let dll_directory = if options.service { None } else { crate::win32::smallapi::dll_directory(parent) };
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
                Some((handle, file.clone(), path))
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
    // And the access its parent's had (#1400).
    let file_access = files.iter().filter_map(|(handle, _, _)| Some((*handle, *state.file_access.get(handle)?))).collect();
    // What stays inheritable in the child, as in its parent.
    let own_inheritable = own
        .iter()
        .map(|&handle| (handle, handle))
        .chain(null_devices.iter().map(|&(handle, theirs, _)| (handle, theirs)))
        .filter(|(handle, _)| state.own_inheritable.contains(handle))
        .map(|(_, theirs)| theirs)
        .collect();
    let null_devices = null_devices.into_iter().map(|(_, theirs, path)| (theirs, path)).collect();
    let kernel_frontier = state.kernel_handles.frontier();
    // (A service's process is started by the service control manager.)
    let started_by_nt = !options.service && (state.x64 || state.needs_nt);
    let unattended = options.service || state.start.unattended;
    // SEM_FAILCRITICALERRORS goes to the child, unless CreateProcess's
    // CREATE_DEFAULT_ERROR_MODE asks for the default.
    let error_mode = if options.creation_flags & 0x0400_0000 != 0 { 0 } else { state.error_mode & 1 };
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
    // Its file is loaded from now on, until it ends: CreateProcess's
    // caller finds it in use at once (#2451).
    crate::win32::shares::loaded::runs(pid, &token, path);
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
        kobj::with(|k| {
            k.script_holders.insert(pid);
            k.note_script(parent_pid, false);
        });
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
        // (The physical screen: the child has its own awareness, #1771.)
        screen: crate::win32::virtualized::host_screen(&state.gui),
        script,
        std_handles,
        std_none,
        std_handles_duplicated: duplicated,
        std_given: options.std_handles.is_some(),
        startup_show: options.show,
        startup_link: options.link.clone(),
        startup_crt_block: options.crt_block.clone(),
        dll_directory,
        files,
        file_access,
        mappings,
        leaves,
        null_devices,
        kernel_frontier,
        sync_handles,
        objects,
        own_inheritable,
        started_by_nt,
        unattended,
        error_mode,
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
            crate::win32::virtualized::set_host_screen(&mut state.gui, self.screen);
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
            state.std_none = self.std_none;
            state.crt_no_std = self.std_none;
            state.std_handles_duplicated = self.std_handles_duplicated;
            state.std_given = self.std_given;
            state.startup_show = self.startup_show;
            state.startup_link = self.startup_link.take();
            state.startup_crt_block = self.startup_crt_block.take();
            crate::win32::smallapi::inherit_dll_directory(&mut state, self.dll_directory.take());
            state.clipboard.system = self.clipboard.clone();
            for (handle, file, path) in self.files.drain(..) {
                state.files.insert(handle, file);
                state.file_paths.insert(handle, path);
            }
            state.file_access.extend(self.file_access.drain(..));
            for (handle, path) in self.null_devices.drain(..) {
                crate::win32::crt::inherit_null_device(&mut state, handle, path);
            }
            state.kernel_handles.reserve_through(self.kernel_frontier);
            state.started_by_nt = self.started_by_nt;
            state.start.unattended = self.unattended;
            state.error_mode = self.error_mode;
            for &handle in &self.sync_handles {
                state.sync.inherited(self.pid, handle);
            }
            for (handle, object, granted) in self.objects.drain(..) {
                state.sync.inherit_object(handle, object, granted);
            }
            state.own_inheritable.extend(self.own_inheritable.drain(..));
            if let Some(block) = &self.environment {
                crate::win32::env::set_given(&mut state.env, block, &self.token);
            }
        }
        if !self.mappings.is_empty() {
            use crate::win32::sync::access;
            let ctx = crate::win32::ApiContext { shared: shared.clone(), ..Default::default() };
            for (handle, mapping, granted) in self.mappings.drain(..) {
                if let kobj::Object::FileMapping { file, path, size, protect } = mapping {
                    crate::win32::xp::take_in_mapping(&ctx, handle, &file, &path, size, protect);
                    access::set_of(&ctx, access::Kind::Section, handle, granted);
                }
            }
        }
        if !self.leaves.is_empty() {
            let ctx = crate::win32::ApiContext { shared: shared.clone(), ..Default::default() };
            for (handle, kind, object) in self.leaves.drain(..) {
                crate::win32::dlls::registry::take_in(&ctx, handle, kind, &object);
            }
        }
        // What it inherited: another process's to duplicate out of it
        // (#1429).
        let inherited = {
            let state = shared.borrow();
            !state.files.is_empty() || !state.sync.objects.is_empty() || !state.file_mappings.is_empty()
        };
        if inherited {
            crate::win32::ipc::export_all(&crate::win32::ApiContext { shared: shared.clone(), ..Default::default() });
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
/// goes back ([`kobj::Kernel::give_back_script`]), its exit code to those
/// who wait for it, and its handles are closed.
pub fn ended(shared: &Rc<RefCell<SharedState>>, code: u32) {
    // What a program it started gave back goes on up with the rest.
    reclaim(shared);
    let (pid, script) = {
        let mut state = shared.borrow_mut();
        // (A helper is lent none at its start, but may be handed it: a
        // GIMP plug-in's dialog, #2309.)
        let handed = kobj::with(|k| k.script_givers.contains_key(&state.pid));
        let script = (!state.helper || handed).then(|| take_script(&mut state).unwrap_or_default());
        // (The keys the script typed to it and it never took were typed
        // all the same: none stays held for the next program, #3007.)
        crate::win32::keystate::held::process_ended(state.gui.held.iter().map(|(event, _)| event).chain(state.gui.input.iter()));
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
/// whose state is no one's to look at (#349). Scripted input it was handed
/// and never took up goes back all the same; what it had taken up is lost
/// with its state, and who waits for that looks no longer.
pub fn ended_pid(pid: u32, code: u32, script: Option<Script>) {
    // What its views of files wrote is in the files (#1401).
    crate::win32::mapped_file::process_ended(pid);
    // The object directories and links only its handles held (#2760).
    crate::win32::ntnames::pid_ended(pid);
    crate::win32::security::handles::process_ended(pid);
    crate::win32::remote::close(pid);
    kobj::with(|k| {
        k.note_script(pid, false);
        let waiting = k.scripts.remove(&pid);
        let lost = || k.script_givers.contains_key(&pid).then(Script::default);
        if let Some(script) = script.or(waiting).or_else(lost) {
            k.give_back_script(pid, script);
        }
        k.end(pid, code);
        k.close_all(pid);
        if let Some(process) = k.processes.get_mut(&pid) {
            process.released = true;
        }
    });
    crate::win32::console_base::process_ended(pid);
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
        k.note_script(me, false);
        // Ended since it was chosen: this one takes it up again.
        let to = if k.running(to) { to } else { me };
        if to != me {
            k.script_givers.insert(to, me);
        }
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
    kobj::with(|k| k.note_script(shared.pid, true));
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
    builtin_stub(file).map(|(function, subsystem)| stub_program_for(function, subsystem))
}

/// [`builtin_program`]'s stub: the function it runs and its subsystem.
fn builtin_stub(file: &str) -> Option<(&'static str, u16)> {
    Some(match file.to_ascii_uppercase().as_str() {
        "RUNDLL32.EXE" => ("OTW_RunDll32", 2),
        // Windows Installer's (`msi::msiexec`).
        "MSIEXEC.EXE" => ("OTW_MsiExec", 2),
        "CONHOST.EXE" => ("OTW_ConHost", 2),
        // A console program.
        "CMD.EXE" => ("OTW_Cmd", 3),
        // COM servers' registration (`regsvr32`); 64-bit for a 64-bit DLL
        // (`builtin_program_for`).
        "REGSVR32.EXE" => ("OTW_RegSvr32", 2),
        // The Open with picker for a file or a link (`openwith`, #2463).
        "OPENWITH.EXE" => ("OTW_OpenWith", 2),
        // The service control manager's command line (`services::sc`).
        "SC.EXE" => ("OTW_Sc", 3),
        // Network settings from the command line: its DNS-over-HTTPS
        // commands (`netcfg::doh::netsh`, #526).
        "NETSH.EXE" => ("OTW_Netsh", 3),
        // The process lists and the ending of them (`proctools`, #3053).
        "TASKLIST.EXE" => (crate::win32::proctools::api::TASKLIST, 3),
        "TASKKILL.EXE" => (crate::win32::proctools::api::TASKKILL, 3),
        // The registry from the command line (`registry::reg_exe`, #2848).
        "REG.EXE" => ("OTW_Reg", 3),
        // The service control manager at boot: the automatic services
        // started (`services::boot`); no console, no window.
        "SERVICES.EXE" => ("OTW_Services", 2),
        // Refused with a line on standard error (`system_programs`, #2741).
        "BCDBOOT.EXE" => (crate::win32::system_programs::BCDBOOT, 3),
        _ => return None,
    })
}

/// [`builtin_program`] at `path` for the command line it is started with:
/// REGSVR32.EXE is as wide as the DLL it registers (Windows' 32-bit
/// regsvr32 hands a 64-bit DLL to the 64-bit one), found from `directory`
/// when its path is relative. One in SysWOW64 is the 32-bit kind a 32-bit
/// program under WOW64 starts through its file system redirector (#511):
/// a WOW64 process itself, with the redirector and the 32-bit registry
/// view ([`as_wow64_program`]). Elsewhere (`SYSTEM`, OTW's 64-bit system
/// folder, which `System32` is with the redirector off and `Sysnative`
/// always) CMD.EXE and the others of [`X64_BUILTINS`] are the x86-64 kind when
/// a program for Windows NT starts them (`by_nt`: a 64-bit one, or a
/// 32-bit one past its redirector), as 64-bit Windows' System32 has them
/// (#535); started by a Windows 95 program (or the shell) they are the
/// 32-bit kind told Windows 95.
pub fn builtin_program_for(path: &[u8], command_line: &[u8], directory: &[u8], by_nt: bool) -> Option<Vec<u8>> {
    builtin_program_on(path, command_line, directory, by_nt, THIS_CPU)
}

/// [`builtin_program_for`] on a kernel for `cpu` (None: hosted). On ARM64
/// the built-in programs are ARM64 ones, but SysWOW64's are x86 ones, as
/// Windows on ARM's SysWOW64 holds x86 programs (its cmd.exe is one, and
/// a 32-bit program's `cmd.exe /c echo %PROCESSOR_ARCHITECTURE%` prints
/// x86, testdata/arch1339-windows.txt): the interpreter runs them under
/// WOW64 (#1339), and so does one given a 32-bit DLL built for Windows NT
/// (#689), as Windows' ARM64 rundll32 and regsvr32 hand those on.
pub fn builtin_program_on(path: &[u8], command_line: &[u8], directory: &[u8], by_nt: bool, cpu: Option<Cpu>) -> Option<Vec<u8>> {
    let file = String::from_utf8_lossy(path.rsplit(|&b| b == b'\\').next().unwrap_or(path)).into_owned();
    if cpu == Some(Cpu::Arm64) {
        let (function, subsystem) = builtin_stub(&file)?;
        if in_syswow64(path) || loads_dll_for_nt(&file, command_line, directory) {
            if trace() {
                eprintln!("[process] {} runs as the x86 {file}", String::from_utf8_lossy(path));
            }
            return Some(as_wow64_program(stub_program_x86_for(function, subsystem)));
        }
        return Some(stub_program_arm64_for(function, subsystem));
    }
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
const X64_BUILTINS: [(&str, &str, u16); 5] = [("CMD.EXE", "OTW_Cmd", 3), ("REG.EXE", "OTW_Reg", 3), ("RUNDLL32.EXE", "OTW_RunDll32", 2), ("MSIEXEC.EXE", "OTW_MsiExec", 2), ("OPENWITH.EXE", "OTW_OpenWith", 2)];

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
/// are ARM64 ones): REGSVR32.EXE for a 64-bit DLL; those of
/// [`X64_BUILTINS`] outside SysWOW64 for a caller for Windows NT (`by_nt`),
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
        stub_program_x86_for(function, subsystem)
    }
}

/// [`stub_program_for`] as a 32-bit x86 image, whatever the kernel's
/// processor: on ARM64, SysWOW64's built-in programs, which the x86
/// interpreter runs (#1339).
pub fn stub_program_x86_for(function: &str, subsystem: u16) -> Vec<u8> {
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

#[cfg(test)]
#[path = "spawn_std_tests.rs"]
mod std_tests;

#[cfg(test)]
#[path = "handle_none_tests.rs"]
mod handle_none_tests;

#[cfg(test)]
#[path = "createfile_w_tests.rs"]
mod createfile_w_tests;

#[cfg(test)]
#[path = "std_close_tests.rs"]
mod std_close_tests;

#[cfg(test)]
#[path = "spawn_thread_tests.rs"]
mod thread_tests;

#[cfg(test)]
#[path = "spawn_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "spawn_top_ended_tests.rs"]
mod top_ended_tests;

#[cfg(test)]
#[path = "spawn_script_tests.rs"]
mod script_back_tests;

#[cfg(test)]
#[path = "spawn3007_tests.rs"]
mod keys3007_tests;

#[cfg(test)]
#[path = "spawn2969_tests.rs"]
mod start_questions_tests;
