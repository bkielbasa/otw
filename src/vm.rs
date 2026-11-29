//! A runnable Win32 program: the kernel loads the executable and its
//! genuine DLLs into a process image, and the Win32 subsystem provides the
//! system calls behind its other imports.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

#[cfg(feature = "std")]
use std::collections::HashMap;
use std::{
    cell::RefCell,
    collections::VecDeque,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
};

#[cfg(feature = "std")]
use crate::kernel::cpu::{self, RunError, RunResult};
use crate::{
    kernel::{
        iat::Iat,
        image::{Image, ImageError},
        loader::MappedModule,
        pe::PeImage,
    },
    win32::{self, ApiContext, SharedState, Win32Imports},
};
#[cfg(feature = "std")]
use crate::win32::{Launcher, LauncherSlot};

const DEFAULT_COMMAND_LINE: &str = "NOTEPAD.EXE";

pub type VmError = ImageError;

/// A Win32 program ready to run: a kernel process image whose system calls
/// go to the Win32 subsystem.
pub struct Vm {
    image: Image,
    api_ctx: ApiContext,
}

impl Vm {
    /// Map a single PE without companion DLLs.
    pub fn new(image: PeImage) -> Result<Self, VmError> {
        Self::with_modules(vec![("target.exe".to_owned(), image)])
    }

    /// Map an executable plus genuine companion DLLs.
    pub fn with_modules(inputs: Vec<(String, PeImage)>) -> Result<Self, VmError> {
        Self::with_modules_shared(
            inputs,
            Rc::new(RefCell::new(SharedState::default())),
            DEFAULT_COMMAND_LINE.to_owned(),
        )
    }

    /// Map an executable whose Win32 state is `shared` (owned by the
    /// caller, e.g. a desktop session).
    pub fn with_modules_shared(
        inputs: Vec<(String, PeImage)>,
        shared: Rc<RefCell<SharedState>>,
        command_line: String,
    ) -> Result<Self, VmError> {
        win32::crt::prepare_drive();
        crate::kernel::memory::set_idle_wait(|timeout| win32::kobj::wait_change(win32::kobj::generation(), timeout));
        let image = Image::load(inputs, &command_line, &Win32Imports, &win32::entry_points())?;
        let api_ctx = ApiContext::for_image(&image, shared);
        Ok(Self { image, api_ctx })
    }

    /// Where the program lives on drive C: (`C:\\DIR\\APP.EXE`): what
    /// GetModuleFileName reports, and the starting current directory.
    pub fn set_program_path(&self, path: &[u8]) {
        let mut shared = self.api_ctx.shared.borrow_mut();
        shared.program_path = path.to_vec();
        if let Some(end) = path.iter().rposition(|&b| b == b'\\') {
            let dir = &path[..end.max(3).min(path.len())];
            shared.current_dir = if dir.len() < 3 { b"C:\\".to_vec() } else { dir.to_vec() };
        }
    }

    /// Where a DLL mapped at start lives on drive C:, for
    /// GetModuleFileName.
    pub fn set_module_path(&self, name: &str, path: &[u8]) {
        for module in self.api_ctx.modules.borrow_mut().iter_mut() {
            if module.name.eq_ignore_ascii_case(name) {
                module.path = path.to_vec();
            }
        }
    }

    /// The executable.
    pub fn image(&self) -> &PeImage {
        self.image.main()
    }

    /// The kernel's process image.
    pub fn process_image(&self) -> &Image {
        &self.image
    }

    pub fn iat(&self) -> &Iat {
        &self.image.iat
    }

    pub fn api_context(&self) -> &ApiContext {
        &self.api_ctx
    }

    pub fn modules(&self) -> &[MappedModule] {
        &self.image.modules
    }

    /// Imports bound to Win32 functions that are implemented.
    pub fn implemented_imports(&self) -> usize {
        self.image
            .iat
            .entries
            .iter()
            .filter(|entry| {
                entry.slot_va != 0 && win32::has_implementation(&entry.dll, &entry.name)
            })
            .count()
    }

    pub fn memory_size(&self) -> usize {
        self.image.modules[0].memory.len()
    }

    pub fn memory(&self) -> &[u8] {
        &self.image.modules[0].memory
    }

    pub fn read_u32(&self, va: u32) -> Option<u32> {
        self.image.read_u32(va)
    }

    pub fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.image.write_u32(va, value)
    }

    #[cfg(feature = "std")]
    /// Execute the program until it calls `ExitProcess` or the CPU reports
    /// an error.
    pub fn run(&self) -> Result<RunResult, RunError> {
        let result = cpu::run(&self.image, Rc::new(self.api_ctx.clone()), None);
        win32::registry::flush();
        result
    }

    #[cfg(feature = "std")]
    /// Execute with a host callback that pumps window-system events into the
    /// guest message queue before blocking message APIs.
    pub fn run_with_pump<'a>(
        &self,
        pump: Box<dyn FnMut(bool) + 'a>,
    ) -> Result<RunResult, RunError> {
        cpu::run(&self.image, Rc::new(self.api_ctx.clone()), Some(pump))
    }

    #[cfg(feature = "std")]
    /// Load the program as a process that shares the CPU with others: it
    /// yields whenever it waits for messages. Drive it with
    /// [`cpu::Process::resume`].
    pub fn start<'a>(&self, pump: Box<dyn FnMut(bool) + 'a>) -> Result<cpu::Process<'a>, RunError> {
        cpu::Process::new(&self.image, Rc::new(self.api_ctx.clone()), Some(pump), true)
    }
}

/// The genuine DLLs a program imports, and the DLLs those import: next to
/// the program, then in drive C:'s system folders (`WINDOWS\SYSTEM`,
/// `WINDOWS\SYSTEM32`, `WINDOWS`; the subsystem's own DLLs are never taken
/// from there). They are mapped as real modules: a real copy of a DLL is
/// used before the subsystem's.
pub fn companion_modules(program: &Path, image: &PeImage) -> Vec<(String, PathBuf, Vec<u8>)> {
    let Some(directory) = program.parent() else {
        return Vec::new();
    };
    let system_dirs: Vec<PathBuf> =
        win32::module::SYSTEM_FOLDERS.iter().filter_map(|dir| win32::crt::host_path(dir.as_bytes())).collect();
    let find_in = |dir: &Path, wanted: &str| -> Option<PathBuf> {
        fs::read_dir(dir).ok()?.flatten().map(|entry| entry.path()).find(|path| {
            path.is_file()
                && path
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().eq_ignore_ascii_case(wanted))
        })
    };
    let mut modules: Vec<(String, PathBuf, Vec<u8>)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut pending: VecDeque<String> = image.imports.iter().map(|dll| dll.dll.clone()).collect();
    while let Some(dll) = pending.pop_front() {
        if !seen.insert(dll.to_ascii_lowercase()) || win32::is_rust_backed_dll(&dll) {
            continue;
        }
        // The program's folder, then the system's (where the subsystem's
        // own DLLs are never taken from). A 64-bit program cannot use
        // 32-bit DLLs, nor the reverse: the search goes on past them.
        let mut dirs = vec![directory.to_path_buf()];
        if !win32::module::subsystem_only(&dll) {
            dirs.extend(system_dirs.iter().cloned());
        }
        let found = dirs.iter().filter_map(|dir| find_in(dir, &dll)).find_map(|path| {
            let bytes = fs::read(&path).ok()?;
            match PeImage::parse(bytes.clone()) {
                Ok(parsed) if parsed.is64 != image.is64 => None,
                Ok(parsed) => Some((path, bytes, parsed.imports.iter().map(|import| import.dll.clone()).collect::<Vec<_>>())),
                Err(_) => Some((path, bytes, Vec::new())),
            }
        });
        let Some((path, bytes, imports)) = found else {
            continue;
        };
        pending.extend(imports);
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or(dll);
        modules.push((name, path, bytes));
    }
    modules.sort_by(|left, right| left.0.cmp(&right.0));
    modules
}

/// A minimal Windows program whose entry point jumps to the subsystem
/// function `KERNEL32!function` (which never returns): Windows' own small
/// programs, such as RUNDLL32.EXE, that OTW carries out itself.
pub fn stub_program(function: &str) -> Vec<u8> {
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
    put16(&mut file, o + 68, 2); // GUI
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

/// Why a program could not be started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartError {
    /// A DLL it needs is missing, or lacks a function it needs: Windows
    /// shows the message and the process ends (`Missing::status`).
    Missing(win32::dlls::Missing),
    /// Not a program, not readable, not there.
    Other(String),
}

impl StartError {
    /// The message box Windows shows for a program that cannot start
    /// because of a DLL: (title, text).
    pub fn message(&self, program: &str) -> Option<(String, String)> {
        match self {
            Self::Missing(missing) => Some((missing.caption(program), missing.text())),
            Self::Other(_) => None,
        }
    }
}

impl From<String> for StartError {
    fn from(error: String) -> Self {
        Self::Other(error)
    }
}

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing(missing) => write!(f, "{missing}"),
            Self::Other(error) => f.write_str(error),
        }
    }
}

/// Whether a program and the DLLs found for it can start: the first DLL
/// it (or one of them) needs that is missing, or function one lacks.
pub fn check_imports(inputs: &[(String, PeImage)]) -> Result<(), StartError> {
    let modules: Vec<(&str, &PeImage)> = inputs.iter().map(|(name, image)| (name.as_str(), image)).collect();
    match win32::dlls::missing_import(&modules) {
        Some(missing) => Err(StartError::Missing(missing)),
        None => Ok(()),
    }
}

impl Vm {
    /// Load a program from drive C: (`path` like `C:\\DIR\\APP.EXE`) with its
    /// genuine DLLs. A program that needs a DLL that is not there (or a
    /// function a DLL lacks) does not start: [`StartError::Missing`].
    pub fn from_drive(path: &[u8], command_line: &[u8], shared: Rc<RefCell<SharedState>>) -> Result<Self, StartError> {
        // The program is read as its process would read it: not from
        // another user's profile.
        let token = shared.borrow().token.clone();
        let host = win32::crt::resolve_as(&token, path, win32::security::FileOp::Read).map_err(|code| match code {
            5 => String::from("Access is denied."),
            _ => String::from("not on drive C:"),
        })?;
        let file = String::from_utf8_lossy(path.rsplit(|&b| b == b'\\').next().unwrap_or(path)).to_ascii_uppercase();
        let bytes = if file == "RUNDLL32.EXE" {
            stub_program("OTW_RunDll32")
        } else {
            fs::read(&host).map_err(|error| error.to_string())?
        };
        let image = PeImage::parse(bytes).map_err(|error| error.to_string())?;
        let name = host
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "PROGRAM.EXE".into());
        let mut inputs = vec![(name, image)];
        let mut paths = Vec::new();
        for (dll, dll_host, bytes) in companion_modules(&host, &inputs[0].1) {
            if let Ok(image) = PeImage::parse(bytes) {
                if let Some(guest) = win32::crt::guest_path_of(&dll_host) {
                    paths.push((dll.clone(), guest));
                }
                inputs.push((dll, image));
            }
        }
        check_imports(&inputs)?;
        let vm = Self::with_modules_shared(inputs, shared, String::from_utf8_lossy(command_line).into_owned())
            .map_err(|error| error.to_string())?;
        vm.set_program_path(path);
        for (dll, guest) in paths {
            vm.set_module_path(&dll, &guest);
        }
        if std::env::var_os("OTW_TRACE_MODULES").is_some() {
            for entry in &vm.image.iat.entries {
                if entry.slot_va != 0 && !win32::has_implementation(&entry.dll, &entry.name) {
                    eprintln!("[module] {}: missing {}!{}", String::from_utf8_lossy(path), entry.dll, entry.name.display());
                }
            }
        }
        Ok(vm)
    }
}

#[cfg(feature = "std")]
/// Where programs started by others show their windows (a desktop
/// session).
pub trait ProgramDisplay {
    fn attach(&self, pid: u32, name: &str, shared: Rc<RefCell<SharedState>>);
    fn detach(&self, pid: u32);
}

#[cfg(feature = "std")]
/// Starts the programs a program creates by running each to the end inside
/// the `CreateProcess` call, as a modal child (installers wait for theirs
/// anyway). The child takes over what is left of the scripted input, and
/// shows its windows in the display's session when there is one.
pub struct NestedLauncher {
    /// Pumps host events while the child waits (the parent's pump).
    pump: Option<Rc<dyn Fn(bool)>>,
    /// Where the child's windows are shown.
    display: Option<Rc<dyn ProgramDisplay>>,
    exits: RefCell<HashMap<u32, u32>>,
    me: RefCell<std::rc::Weak<NestedLauncher>>,
}

#[cfg(feature = "std")]
impl NestedLauncher {
    pub fn new(pump: Option<Rc<dyn Fn(bool)>>, display: Option<Rc<dyn ProgramDisplay>>) -> Rc<Self> {
        let launcher = Rc::new(Self {
            pump,
            display,
            exits: RefCell::new(HashMap::new()),
            me: RefCell::new(std::rc::Weak::new()),
        });
        *launcher.me.borrow_mut() = Rc::downgrade(&launcher);
        launcher
    }

    /// Install into a program's Win32 state.
    pub fn install(self: &Rc<Self>, shared: &Rc<RefCell<SharedState>>) {
        shared.borrow_mut().launcher = LauncherSlot(Some(self.clone()));
    }
}

#[cfg(feature = "std")]
impl Launcher for NestedLauncher {
    fn start(&self, parent: &ApiContext, path: &[u8], command_line: &[u8], directory: &[u8]) -> Result<u32, String> {
        let shared = Rc::new(RefCell::new(SharedState::default()));
        {
            let mut parent_state = parent.shared.borrow_mut();
            let mut child = shared.borrow_mut();
            // A child runs as its parent (or elevated, as agreed).
            child.token = parent_state.pending_token.take().unwrap_or_else(|| parent_state.token.clone());
            child.gui.screen = parent_state.gui.screen;
            child.gui.script = parent_state.gui.script.take();
            child.gui.script_wait = std::mem::take(&mut parent_state.gui.script_wait);
            child.gui.script_until = parent_state.gui.script_until.take();
        }
        if let Some(me) = self.me.borrow().upgrade() {
            me.install(&shared);
        }
        if let Some(environment) = parent.shared.borrow_mut().pending_environment.take() {
            win32::env::set_all(&mut shared.borrow_mut().env, &environment);
        }
        let vm = match Vm::from_drive(path, command_line, shared.clone()) {
            Ok(vm) => vm,
            Err(error) => {
                parent.shared.borrow_mut().gui.script = shared.borrow_mut().gui.script.take();
                // A DLL it needs is missing: the process is created, the
                // message shown, and it ends at once, as on Windows.
                let StartError::Missing(missing) = error else {
                    return Err(error.to_string());
                };
                let name = String::from_utf8_lossy(path.rsplit(|&b| b == b'\\').next().unwrap_or(path)).into_owned();
                eprintln!("[process] {}: {}", missing.caption(&name), missing.text());
                let parent_pid = parent.shared.borrow().pid;
                let pid = win32::kobj::with(|k| k.new_pid(parent_pid, false));
                self.exits.borrow_mut().insert(pid, missing.status());
                win32::kobj::with(|k| k.end(pid, missing.status()));
                return Ok(pid);
            }
        };
        if !directory.is_empty() {
            shared.borrow_mut().current_dir = directory.to_vec();
        }
        let parent_pid = parent.shared.borrow().pid;
        let pid = win32::kobj::with(|k| k.new_pid(parent_pid, false));
        shared.borrow_mut().pid = pid;
        let name = String::from_utf8_lossy(path.rsplit(|&b| b == b'\\').next().unwrap_or(path)).into_owned();
        if let Some(session) = &self.display {
            session.attach(pid, &name, shared.clone());
        }
        // The parent answers no messages until its child ends.
        win32::kobj::with(|k| k.set_waiting_for_child(parent_pid, true));
        let result = match &self.pump {
            Some(pump) => {
                let pump = pump.clone();
                vm.run_with_pump(Box::new(move |block| pump(block)))
            }
            None => vm.run(),
        };
        win32::kobj::with(|k| k.set_waiting_for_child(parent_pid, false));
        if let Some(session) = &self.display {
            session.detach(pid);
        }
        win32::registry::flush();
        // The rest of the script goes back to the parent.
        parent.shared.borrow_mut().gui.script = shared.borrow_mut().gui.script.take();
        parent.shared.borrow_mut().gui.script_until = shared.borrow_mut().gui.script_until.take();
        let code = match result {
            Ok(result) => result.exit_code,
            Err(error) => {
                eprintln!("[process] {name} failed: {error}");
                0xC000_0005
            }
        };
        if std::env::var_os("OTW_TRACE_THREADS").is_some() {
            eprintln!("[process] {name} (process {pid}) exited with {code:#x}");
        }
        self.exits.borrow_mut().insert(pid, code);
        win32::kobj::with(|k| k.end(pid, code));
        Ok(pid)
    }

    fn exit_code(&self, pid: u32) -> Option<u32> {
        self.exits.borrow().get(&pid).copied().or_else(|| win32::kobj::exit_code(pid))
    }

    fn start_with(&self, parent: &ApiContext, path: &[u8], command_line: &[u8], directory: &[u8], options: win32::LaunchOptions) -> Result<u32, String> {
        // A 64-bit program a 64-bit program starts with handles to share
        // runs alongside it (the content processes of a browser talk to
        // theirs through pipes while both run); others run to the end
        // inside the call, in the parent's place on the screen (a program
        // that restarts itself, a helper it waits for).
        let child64 = win32::crt::host_path(path)
            .and_then(|host| fs::read(host).ok())
            .and_then(|bytes| PeImage::parse(bytes).ok())
            .is_some_and(|image| image.is64);
        let parent_pid = parent.shared.borrow().pid;
        let shares = options.inherit
            && match &options.handles {
                Some(handles) => handles.iter().any(|&h| win32::kobj::with(|k| k.owns(parent_pid, h))),
                None => win32::kobj::with(|k| !k.inheritable(parent_pid).is_empty()),
            };
        if !options.alongside && !(child64 && parent.shared.borrow().x64 && shares) {
            if std::env::var_os("OTW_TRACE_THREADS").is_some() {
                for entry in options.environment.iter().flatten().filter(|e| e.starts_with("MOZ_") || e.starts_with("XRE_")) {
                    eprintln!("[process]   {entry}");
                }
            }
            if let Some(environment) = options.environment {
                // The child starts from the environment it was given.
                parent.shared.borrow_mut().pending_environment = Some(environment);
            }
            return self.start(parent, path, command_line, directory);
        }
        start_alongside(parent, path, command_line, directory, options)
    }
}

#[cfg(feature = "std")]
/// Start a program on a host thread of its own, to run alongside the
/// others: it shares only the kernel objects in [`win32::kobj`] with them
/// (and the drive). Returns its process ID.
fn start_alongside(parent: &ApiContext, path: &[u8], command_line: &[u8], directory: &[u8], options: win32::LaunchOptions) -> Result<u32, String> {
    let parent_pid = parent.shared.borrow().pid;
    let pid = win32::kobj::with(|k| {
        let pid = k.new_pid(parent_pid, options.suspended);
        if options.inherit {
            let handles = options.handles.clone().unwrap_or_else(|| k.inheritable(parent_pid));
            for handle in handles {
                // Inherited handles keep their numbers.
                if k.owns(parent_pid, handle) {
                    k.duplicate(parent_pid, handle, pid, Some(handle));
                }
            }
        }
        pid
    });
    let screen = parent.shared.borrow().gui.screen;
    let token = {
        let mut parent = parent.shared.borrow_mut();
        parent.pending_token.take().unwrap_or_else(|| parent.token.clone())
    };
    let environment = options.environment.clone();
    // A program in its own right (an elevated copy of its parent) takes
    // over the scripted input and keeps its registry changes; a helper (a
    // browser's content process) has no input of its own.
    let helper = !options.alongside;
    let script = if helper { None } else { parent.shared.borrow_mut().gui.script.take() };
    let (path, command_line, directory) = (path.to_vec(), command_line.to_vec(), directory.to_vec());
    let name = String::from_utf8_lossy(path.rsplit(|&b| b == b'\\').next().unwrap_or(&path)).into_owned();
    if std::env::var_os("OTW_TRACE_THREADS").is_some() {
        eprintln!("[process] {name} starts as process {pid:#x} alongside {parent_pid:#x}: {}", String::from_utf8_lossy(&command_line));
        for entry in options.environment.iter().flatten().filter(|e| e.starts_with("MOZ_") || e.starts_with("XRE_")) {
            eprintln!("[process]   {entry}");
        }
    }
    std::thread::Builder::new()
        .name(format!("{name} {pid:#x}"))
        .stack_size(256 << 20)
        .spawn(move || {
            if helper {
                win32::registry::set_read_only();
            }
            let shared = Rc::new(RefCell::new(SharedState::default()));
            {
                let mut state = shared.borrow_mut();
                state.pid = pid;
                state.alongside = helper;
                state.token = token;
                state.gui.screen = screen;
                state.gui.script = Some(script.unwrap_or_default());
                if let Some(block) = &environment {
                    win32::env::set_all(&mut state.env, block);
                }
            }
            NestedLauncher::new(None, None).install(&shared);
            let code = match Vm::from_drive(&path, &command_line, shared.clone()) {
                Ok(vm) => {
                    if !directory.is_empty() {
                        shared.borrow_mut().current_dir = directory.clone();
                    }
                    loop {
                        let generation = win32::kobj::generation();
                        if !win32::kobj::with(|k| k.processes.get(&pid).is_some_and(|p| p.suspended && p.exit.is_none())) {
                            break;
                        }
                        win32::kobj::wait_change(generation, std::time::Duration::from_millis(50));
                    }
                    match vm.run() {
                        Ok(result) => result.exit_code,
                        Err(error) => {
                            eprintln!("[process] {name} (process {pid:#x}) failed: {error}");
                            0xC000_0005
                        }
                    }
                }
                Err(error) => {
                    eprintln!("[process] {name} (process {pid:#x}) did not load: {error}");
                    match &error {
                        StartError::Missing(missing) => missing.status(),
                        StartError::Other(_) => win32::dlls::STATUS_DLL_NOT_FOUND,
                    }
                }
            };
            if std::env::var_os("OTW_TRACE_THREADS").is_some() {
                eprintln!("[process] {name} (process {pid:#x}) exited with {code:#x}");
            }
            // What it put in the registry stays (this thread's copy of it).
            win32::registry::flush();
            win32::kobj::with(|k| {
                k.end(pid, code);
                k.close_all(pid);
            });
            win32::kobj::notify();
        })
        .map_err(|error| error.to_string())?;
    Ok(pid)
}

#[cfg(all(test, feature = "std"))]
mod tests {
    use super::*;
    use crate::kernel::pe::testing::pe;
    use crate::win32::dlls::Missing;

    /// A drive C: of this test's own, removed after it.
    struct Drive(PathBuf);

    impl Drop for Drive {
        fn drop(&mut self) {
            crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn drive(tag: &str, files: &[(&str, Vec<u8>)]) -> Drive {
        let root = std::env::temp_dir().join(format!("otw-dlls-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for (path, bytes) in files {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = Some(root.clone()));
        Drive(root)
    }

    /// NotepadNext's shape: a 64-bit program needing the Visual C++
    /// runtime, which needs the universal C runtime (the system's).
    fn program() -> Vec<u8> {
        pe(true, false, &[("KERNEL32.dll", &["Sleep"]), ("MSVCP140.dll", &["_Thrd_yield"]), ("VCRUNTIME140.dll", &["memcpy"])], &[])
    }

    fn msvcp140(is64: bool) -> Vec<u8> {
        pe(is64, true, &[("VCRUNTIME140.dll", &["memcpy"]), ("api-ms-win-crt-runtime-l1-1-0.dll", &["_initterm"])], &["_Thrd_yield"])
    }

    fn vcruntime140(is64: bool) -> Vec<u8> {
        pe(is64, true, &[("KERNEL32.dll", &["RtlUnwindEx"])], &["memcpy"])
    }

    fn inputs(host: &Path) -> Vec<(String, PeImage)> {
        let mut inputs = vec![(String::from("App.exe"), PeImage::parse(fs::read(host).unwrap()).unwrap())];
        for (name, _, bytes) in companion_modules(host, &inputs[0].1) {
            inputs.push((name, PeImage::parse(bytes).unwrap()));
        }
        inputs
    }

    #[test]
    fn without_the_visual_cpp_runtime_a_program_does_not_start() {
        let c = drive("none", &[("Program Files/App/App.exe", program())]);
        let error = Vm::from_drive(b"C:\\Program Files\\App\\App.exe", b"App.exe", Rc::new(RefCell::new(SharedState::default())))
            .err()
            .expect("it must not start");
        assert_eq!(error, StartError::Missing(Missing::Dll("MSVCP140.dll".into())));
        let (title, text) = error.message("C:\\Program Files\\App\\App.exe").unwrap();
        assert_eq!(title, "App.exe - System Error");
        assert!(text.starts_with("The code execution cannot proceed because MSVCP140.dll was not found."));
        drop(c);
    }

    #[test]
    fn the_runtime_installed_in_the_system_folder_is_used() {
        for system in ["WINDOWS/SYSTEM", "WINDOWS/system32"] {
            let c = drive(
                &format!("system-{}", system.len()),
                &[
                    ("Program Files/App/App.exe", program()),
                    (&format!("{system}/msvcp140.dll"), msvcp140(true)),
                    (&format!("{system}/VCRUNTIME140.dll"), vcruntime140(true)),
                ],
            );
            let inputs = inputs(&c.0.join("Program Files/App/App.exe"));
            let names: Vec<&str> = inputs.iter().map(|(name, _)| name.as_str()).collect();
            assert_eq!(names, ["App.exe", "VCRUNTIME140.dll", "msvcp140.dll"], "{system}");
            assert_eq!(check_imports(&inputs), Ok(()));
        }
    }

    #[test]
    fn the_programs_own_copy_comes_first_and_one_of_the_other_kind_is_passed_over() {
        // Firefox brings its own runtime; a 32-bit copy is no use to a
        // 64-bit program, and the search goes on to the system folder.
        let c = drive(
            "own",
            &[
                ("Program Files/App/App.exe", program()),
                ("Program Files/App/MSVCP140.dll", msvcp140(true)),
                ("Program Files/App/VCRUNTIME140.dll", vcruntime140(false)),
                ("WINDOWS/SYSTEM/VCRUNTIME140.dll", vcruntime140(true)),
                ("WINDOWS/SYSTEM/MSVCP140.dll", pe(true, true, &[], &[])),
            ],
        );
        let found = companion_modules(&c.0.join("Program Files/App/App.exe"), &PeImage::parse(program()).unwrap());
        let places: Vec<String> =
            found.iter().map(|(name, path, _)| format!("{name} {}", path.parent().unwrap().file_name().unwrap().to_string_lossy())).collect();
        assert_eq!(places, ["MSVCP140.dll App", "VCRUNTIME140.dll SYSTEM"]);
        assert_eq!(check_imports(&inputs(&c.0.join("Program Files/App/App.exe"))), Ok(()));
    }

    #[test]
    fn a_runtime_lacking_a_function_the_program_needs_stops_it() {
        let c = drive(
            "old",
            &[
                ("Program Files/App/App.exe", program()),
                ("WINDOWS/SYSTEM/MSVCP140.dll", pe(true, true, &[("VCRUNTIME140.dll", &["memcpy"])], &["_Thrd_sleep"])),
                ("WINDOWS/SYSTEM/VCRUNTIME140.dll", vcruntime140(true)),
            ],
        );
        let error = Vm::from_drive(b"C:\\Program Files\\App\\App.exe", b"App.exe", Rc::new(RefCell::new(SharedState::default()))).err();
        assert_eq!(error, Some(StartError::Missing(Missing::EntryPoint { dll: "MSVCP140.dll".into(), name: "_Thrd_yield".into() })));
        drop(c);
    }
}
