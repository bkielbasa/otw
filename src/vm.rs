//! A runnable Win32 program: the kernel loads the executable and its
//! genuine DLLs into a process image, and the Win32 subsystem provides the
//! system calls behind its other imports.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{
    cell::RefCell,
    collections::VecDeque,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
};

#[cfg(feature = "emulator")]
use crate::kernel::{cpu::{self, RunError, RunResult}, cpu_arm64};
use crate::{
    kernel::{
        iat::Iat,
        image::{Image, ImageError},
        loader::MappedModule,
        pe::PeImage,
    },
    win32::{self, ApiContext, SharedState, Win32Imports},
};
#[cfg(feature = "emulator")]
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
        // The DLL families outside the core, before the image names their
        // entry points (#401).
        crate::leaves::register();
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
        // Its file refuses a writer and a delete while it runs (#2451).
        win32::shares::loaded::runs(shared.pid, &shared.token, path);
        if let Some(end) = path.iter().rposition(|&b| b == b'\\') {
            let dir = &path[..end.max(3).min(path.len())];
            shared.current_dir = if dir.len() < 3 { b"C:\\".to_vec() } else { dir.to_vec() };
        }
        drop(shared);
        // The files of its side-by-side assemblies are there (#2653).
        win32::sxs::program_starts(&self.api_ctx, self.image.main(), path);
    }

    /// Where a DLL mapped at start lives on drive C:, for
    /// GetModuleFileName; `private` when a side-by-side assembly has it.
    pub fn set_module_path(&self, name: &str, path: &[u8], private: bool) {
        for module in self.api_ctx.modules.borrow_mut().iter_mut() {
            if module.name.eq_ignore_ascii_case(name) {
                module.path = path.to_vec();
                module.private = private;
                // (A native DLL override is no file of the drive.)
                if !win32::native_dlls::overridden(name) {
                    win32::shares::loaded::started_with(self.api_ctx.shared.borrow().pid, module.image_base, path);
                }
            }
        }
    }

    /// Where the DLLs mapped at start live, from their host files: each on
    /// the drive that holds it now. (Asked once the process is made, not as
    /// the files are found: the runner shows a program's own folder as
    /// drive D: only after it read its DLLs, and python314.dll and
    /// libvlccore.dll look for their files beside themselves, #2659, #2661.)
    /// With each, whether a side-by-side assembly has it (#2653).
    pub fn set_module_files(&self, files: &[(String, PathBuf, bool)]) {
        for (name, host, private) in files {
            if let Some(guest) = win32::crt::guest_path_of(host).or_else(|| win32::native_dlls::guest_path_of(host)) {
                self.set_module_path(name, &guest, *private);
            }
        }
    }

    /// Says the native DLL overrides mapped at start and what of their
    /// imports OTW lacks (#2124; nothing when the mode is off).
    pub fn note_native_dlls(&self) -> Vec<win32::native_dlls::Loaded> {
        win32::native_dlls::note_start(&self.api_ctx, &self.image.modules, &self.image.iat.entries)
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

    /// The fonts installed for everyone and for the program's user, for a
    /// program run with no shell before it (`otw-vm --run`): the shell
    /// reads them at its start (#2475). Whether there are any.
    pub fn load_installed_fonts(&self) -> bool {
        crate::win32::fonts::installed::load_for(&self.api_ctx)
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

    pub fn memory(&self) -> &crate::kernel::image_memory::ImageMemory {
        &self.image.modules[0].memory
    }

    pub fn read_u32(&self, va: u32) -> Option<u32> {
        self.image.read_u32(va)
    }

    pub fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.image.write_u32(va, value)
    }

    #[cfg(feature = "emulator")]
    /// Execute the program until it calls `ExitProcess` or the CPU reports
    /// an error. The headless runner's first program (process 1) ends the
    /// run: what it left running is stopped ([`win32::spawn::Leftovers::Stop`]).
    pub fn run(&self) -> Result<RunResult, RunError> {
        self.run_then(win32::spawn::Leftovers::Stop)
    }

    #[cfg(feature = "emulator")]
    /// [`Vm::run`], with what the headless runner's first program (process
    /// 1) left running once it ended stopped, waited for or left
    /// (`leftovers`, #762). For another process it is [`Vm::run`].
    pub fn run_then(&self, leftovers: win32::spawn::Leftovers) -> Result<RunResult, RunError> {
        let first = self.api_ctx.shared.borrow().pid == win32::tid::first_program();
        if first {
            win32::spawn::new_run();
        }
        let syscalls = Rc::new(self.api_ctx.clone());
        let result = if self.image.main().is_arm64() {
            cpu_arm64::run_arm64(&self.image, syscalls, None)
        } else {
            cpu::run(&self.image, syscalls, None)
        };
        win32::registry::flush();
        win32::security::kept_writer::flush();
        if first {
            end_run(leftovers);
        }
        result
    }

    #[cfg(feature = "emulator")]
    /// [`Vm::run_then`] of a program nothing asks about its image any more:
    /// the files' bytes and the images as laid out go once the process has
    /// its own copy (#2208: 460 MB for each of VS Code's eight processes).
    pub fn run_owned(self, leftovers: win32::spawn::Leftovers) -> Result<RunResult, RunError> {
        let first = self.api_ctx.shared.borrow().pid == win32::tid::first_program();
        if first {
            win32::spawn::new_run();
        }
        let result = self.into_process().and_then(|mut process| loop {
            if let Some(result) = process.resume()? {
                break Ok(result);
            }
        });
        win32::registry::flush();
        win32::security::kept_writer::flush();
        if first {
            end_run(leftovers);
        }
        result
    }

    /// The images go: a process has been made of them, and nothing asks
    /// about them any more ([`Image::let_go`]).
    pub fn let_go_images(&mut self) {
        self.image.let_go();
    }

    #[cfg(feature = "emulator")]
    /// The program loaded into a process of its own, its images let go.
    fn into_process(self) -> Result<cpu::Process<'static>, RunError> {
        let Self { image, api_ctx } = self;
        cpu::Process::new(&image, Rc::new(api_ctx), None, false)
    }

    #[cfg(feature = "emulator")]
    /// Execute with a host callback that pumps window-system events into the
    /// guest message queue before blocking message APIs.
    pub fn run_with_pump<'a>(
        &self,
        pump: Box<dyn FnMut(bool) + 'a>,
    ) -> Result<RunResult, RunError> {
        let syscalls = Rc::new(self.api_ctx.clone());
        if self.image.main().is_arm64() {
            cpu_arm64::run_arm64(&self.image, syscalls, Some(pump))
        } else {
            cpu::run(&self.image, syscalls, Some(pump))
        }
    }

    #[cfg(feature = "emulator")]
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
    companion_modules_with(program, image, None)
}

/// [`companion_modules`], with SetDllDirectory's folder (the process's,
/// which it got from its parent: `smallapi::dll_directory`, #2145)
/// searched after the program's: GIMP's plug-ins import libgimp from
/// GIMP's `bin`, the folder GIMP sets.
pub fn companion_modules_with(program: &Path, image: &PeImage, dll_directory: Option<PathBuf>) -> Vec<(String, PathBuf, Vec<u8>)> {
    let modules = start_modules(program, image, dll_directory, &[]).unwrap_or_default();
    // (A file that is no DLL has none.)
    let bytes = |module: &StartModule| match module.image.as_ref().ok()? {
        image if image.parts.is_some() => fs::read(&module.host).ok(),
        image => Some(image.bytes.to_vec()),
    };
    modules.into_iter().filter_map(|module| Some((module.name.clone(), module.host.clone(), bytes(&module)?))).collect()
}

/// A DLL a program starts with.
pub struct StartModule {
    pub name: String,
    pub host: PathBuf,
    /// Its image, or what is wrong with the file found for it.
    pub image: Result<PeImage, crate::kernel::pe::PeError>,
    /// A side-by-side assembly's file (`win32::sxs`, #2653).
    pub private: bool,
}

/// [`companion_modules_with`], or why the program cannot start: a
/// side-by-side assembly its manifest, or a DLL's, depends on is missing.
/// A file of the DLL's assemblies, or of the program's, is taken before
/// any other and looked for nowhere else. `last`: the folders searched
/// after the system's, the current one and those on the PATH (#2963).
pub fn start_modules(program: &Path, image: &PeImage, dll_directory: Option<PathBuf>, last: &[PathBuf]) -> Result<Vec<StartModule>, StartError> {
    use win32::{program_file::{self, Unread}, sxs};
    let side_by_side = || StartError::Missing(win32::dlls::Missing::SideBySide);
    let Some(directory) = program.parent() else {
        return Ok(Vec::new());
    };
    // Whose assemblies: a folder, and its files from there.
    type Assemblies = Rc<(PathBuf, sxs::Files)>;
    let own: Assemblies = Rc::new((directory.to_path_buf(), sxs::of_program(image, program).ok_or_else(side_by_side)?));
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
    let mut modules: Vec<StartModule> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    // The DLLs needed, with the assemblies of the DLL that needs each.
    let mut pending: VecDeque<(String, Assemblies)> = image.imports.iter().map(|dll| (dll.dll.clone(), own.clone())).collect();
    while let Some((dll, by)) = pending.pop_front() {
        if !seen.insert(dll.to_ascii_lowercase()) {
            continue;
        }
        // A native DLL override (#2124): the developer's file, whatever
        // OTW's own is.
        let native = win32::native_dlls::companion(&dll, image);
        // Nor a file named as a KnownDLL, wherever it lies (#1130).
        if native.is_none() && (win32::is_rust_backed_dll(&dll) || win32::module::known_dll(&dll)) {
            continue;
        }
        // The program's folder, then the system's (where the subsystem's
        // own DLLs are never taken from). A 64-bit program cannot use
        // 32-bit DLLs, nor the reverse: the search goes on past them.
        let mut dirs = vec![directory.to_path_buf()];
        dirs.extend(dll_directory.iter().cloned());
        if !win32::module::subsystem_only(&dll) {
            dirs.extend(system_dirs.iter().chain(last).cloned());
        }
        // A file of the assemblies its DLL, or the program, depends on.
        let assemblies = [&by, &own].into_iter().filter(|_| native.is_none() && !win32::module::subsystem_only(&dll));
        let listed = assemblies.filter_map(|assemblies| Some((&assemblies.0, assemblies.1.find_dll(&dll)?))).next();
        let private = listed.is_some();
        let mut files: Box<dyn Iterator<Item = PathBuf>> = match listed {
            Some((folder, file)) => Box::new(sxs::file_in(folder, &file).into_iter()),
            None => Box::new(dirs.iter().filter_map(|dir| find_in(dir, &dll))),
        };
        let mut needs = by.clone();
        let mut broken = false;
        // Its file cannot be read for want of memory (#2853).
        let mut short = false;
        let native = native.map(|(path, image)| (path, Ok(image)));
        let found = native.or_else(|| files.find_map(|path| {
            match program_file::image(&path) {
                Ok(parsed) if parsed.is64 != image.is64 || parsed.machine != image.machine => None,
                // OTW's own file of a DLL it provides is there to be opened,
                // not run, as for LoadLibrary (`module::read_dll`, #2891).
                Ok(parsed) if win32::system_files::is_own(&parsed.bytes) => None,
                Ok(parsed) => {
                    match sxs::of_dll(&parsed, &path, false) {
                        Ok(Some(files)) => needs = Rc::new((path.parent()?.to_path_buf(), files)),
                        Ok(None) => {}
                        Err(_) => broken = true,
                    }
                    Some((path, Ok(parsed)))
                }
                Err(Unread::Image(error)) => Some((path, Err(error))),
                Err(error) => {
                    short |= error == Unread::NoMemory;
                    None
                }
            }
        }));
        drop(files);
        if short {
            return Err(StartError::NoMemory(format!("no room for {dll}")));
        }
        if broken {
            return Err(side_by_side());
        }
        let Some((host, found)) = found else {
            continue;
        };
        pending.extend(found.iter().flat_map(|image| &image.imports).map(|import| (import.dll.clone(), needs.clone())));
        let name = host
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or(dll);
        modules.push(StartModule { name, host, image: found, private });
    }
    modules.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(modules)
}

pub use crate::win32::spawn::{builtin_program, builtin_program_for, stub_program, stub_program_for};

/// Why a program could not be started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartError {
    /// A DLL it needs is missing, or lacks a function it needs: Windows
    /// shows the message and the process ends (`Missing::status`).
    Missing(win32::dlls::Missing),
    /// It has no relocations and cannot have the address it was linked at
    /// (what is wrong, said): the process ends with
    /// STATUS_CONFLICTING_ADDRESSES (#2652).
    Conflicting(String),
    /// There is no memory for it or its DLLs (what for, said): the process
    /// ends with STATUS_NO_MEMORY, everything taken for it given back
    /// (#2853).
    NoMemory(String),
    /// Not a program, not readable, not there.
    Other(String),
}

impl StartError {
    /// The message box Windows shows for a program that cannot start
    /// because of a DLL or of its address: (title, text).
    pub fn message(&self, program: &str) -> Option<(String, String)> {
        match self {
            Self::Missing(missing) => Some((missing.caption(program), missing.text())),
            Self::Conflicting(why) => {
                let name = program.rsplit('\\').next().unwrap_or(program);
                Some((format!("{name} - Application Error"), format!("{name} cannot start: {why}.")))
            }
            Self::NoMemory(_) => {
                let name = program.rsplit('\\').next().unwrap_or(program);
                Some((format!("{name} - Application Error"), format!("There is not enough memory to start {name}. Close some programs and try again.")))
            }
            Self::Other(_) => None,
        }
    }
}

impl From<VmError> for StartError {
    fn from(error: VmError) -> Self {
        match error {
            VmError::NoMemory(what) => Self::NoMemory(what),
            error => Self::Other(error.to_string()),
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
            Self::NoMemory(what) => write!(f, "not enough memory: {what}"),
            Self::Conflicting(error) | Self::Other(error) => f.write_str(error),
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
        // (A sandbox's restricted token is not what the program is read
        // with: Windows maps the image for the process that creates it.)
        let mut token = shared.borrow().token.clone();
        token.limits = Default::default();
        let host = win32::crt::resolve_as(&token, path, win32::security::FileOp::Read).map_err(|code| match code {
            5 => String::from("Access is denied."),
            _ => String::from("not on drive C:"),
        })?;
        let (directory, by_nt) = {
            let shared = shared.borrow();
            (shared.current_dir.clone(), shared.started_by_nt)
        };
        use win32::program_file::{self, Unread};
        let image = match builtin_program_for(path, command_line, &directory, by_nt) {
            Some(bytes) => program_file::from_bytes(bytes),
            None => program_file::program(&host),
        };
        let image = image.map_err(|error| match error {
            Unread::NoMemory => StartError::NoMemory(error.to_string()),
            Unread::Image(crate::kernel::pe::PeError::NoPlaceAtBase(_)) => StartError::Conflicting(error.to_string()),
            error => StartError::Other(error.to_string()),
        })?;
        if crate::kernel::link_base::conflicts(&image) {
            return Err(StartError::Conflicting(crate::kernel::pe::PeError::NoPlaceAtBase(image.preferred_base).to_string()));
        }
        let name = host
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "PROGRAM.EXE".into());
        let mut inputs = vec![(name, image)];
        let mut files = Vec::new();
        let dll_directory = win32::smallapi::dll_directory(&ApiContext { shared: shared.clone(), ..ApiContext::default() })
            .and_then(|folder| win32::crt::host_path(String::from_utf16_lossy(&folder).as_bytes()));
        // The current folder, then the PATH the program is given: MinGW-w64's
        // gdb.exe starts the real one with Python's folder on it (#2963).
        let on_path = win32::env::path_at_start(&shared.borrow(), &String::from_utf8_lossy(path));
        let on_path = on_path.split(';').map(str::trim).filter(|folder| !folder.is_empty());
        let last: Vec<PathBuf> = std::iter::once(directory.clone())
            .chain(on_path.map(|folder| win32::crt::absolute_in(&directory, folder.as_bytes())))
            .filter_map(|folder| win32::crt::host_path(&folder))
            .collect();
        for StartModule { name: dll, host: dll_host, image, private } in start_modules(&host, &inputs[0].1, dll_directory, &last)? {
            match image {
                Ok(image) => {
                    files.push((dll.clone(), dll_host, private));
                    inputs.push((dll, image));
                }
                // Said, as the runner says it: the program is then told
                // the DLL "was not found".
                Err(error) => eprintln!("ignoring {}: {error}", dll_host.display()),
            }
        }
        if let Err(error) = check_imports(&inputs) {
            crate::vc_runtime::note_missing(&inputs, path, &shared);
            return Err(error);
        }
        let vm = Self::with_modules_shared(inputs, shared, String::from_utf8_lossy(command_line).into_owned())?;
        vm.set_program_path(path);
        vm.set_module_files(&files);
        vm.note_native_dlls();
        // A console program gets its console (its parent's, or a new one).
        win32::console::process_starting(vm.api_context(), vm.image().subsystem() == 3, &String::from_utf8_lossy(path));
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

/// How long the end of a run waits for the programs it stopped to be
/// let go.
#[cfg(feature = "emulator")]
const STOPPED_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

#[cfg(feature = "emulator")]
/// The headless runner's first program ended: do with what it left
/// running as `leftovers` says (#762). Programs stopped are waited for
/// until their runner has let them go (up to [`STOPPED_WAIT`],
/// `spawn::unreleased`): one not yet let go when the next run starts
/// gives back what it held of the script in the middle of that run.
fn end_run(leftovers: win32::spawn::Leftovers) {
    use win32::spawn::{self, Leftovers};
    let poll = std::time::Duration::from_millis(50);
    if leftovers == Leftovers::Leave {
        return;
    }
    if leftovers == Leftovers::Wait {
        // (The first program is not ended as those it starts are; its
        // pseudoconsoles close with it all the same, #2914.)
        win32::console::pseudo::close_made_by(win32::tid::first_program());
        spawn::wait_for_descendants(poll);
    }
    let stopped = spawn::stop_leftovers();
    let deadline = std::time::Instant::now() + STOPPED_WAIT;
    loop {
        let since = win32::kobj::generation();
        let left = spawn::unreleased(&stopped);
        if left.is_empty() {
            return;
        }
        if std::time::Instant::now() >= deadline {
            eprintln!("[process] the run ends with {left:x?} stopped but not yet let go");
            return;
        }
        win32::kobj::wait_change(since, poll);
    }
}

/// The processes whose [`NestedLauncher`] host thread has not returned
/// yet (#770: one another process ended while it waited parked its thread
/// for good, VM and all).
#[cfg(feature = "emulator")]
static NESTED_RUNNING: std::sync::Mutex<std::collections::BTreeSet<u32>> = std::sync::Mutex::new(std::collections::BTreeSet::new());

/// Whether process `pid`'s host thread (started by [`NestedLauncher`])
/// still runs: its VM is dropped and its process let go once it does not.
#[cfg(feature = "emulator")]
pub fn nested_running(pid: u32) -> bool {
    NESTED_RUNNING.lock().unwrap_or_else(|p| p.into_inner()).contains(&pid)
}

/// Takes a process off [`NESTED_RUNNING`] as its host thread returns
/// (or unwinds).
#[cfg(feature = "emulator")]
struct NestedThread(u32);

#[cfg(feature = "emulator")]
impl Drop for NestedThread {
    fn drop(&mut self) {
        NESTED_RUNNING.lock().unwrap_or_else(|p| p.into_inner()).remove(&self.0);
    }
}

#[cfg(feature = "emulator")]
/// Starts the programs a program creates: each on a host thread of its
/// own, with a VM of its own, to run alongside the others (see
/// `win32::spawn`). They share only the kernel objects in [`win32::kobj`]
/// with each other (and the drive and its registry).
pub struct NestedLauncher;

#[cfg(feature = "emulator")]
impl NestedLauncher {
    pub fn new() -> Rc<Self> {
        Rc::new(Self)
    }

    /// Install into a program's Win32 state.
    pub fn install(self: &Rc<Self>, shared: &Rc<RefCell<SharedState>>) {
        shared.borrow_mut().launcher = LauncherSlot(Some(self.clone()));
    }
}

#[cfg(feature = "emulator")]
impl Launcher for NestedLauncher {
    fn start(&self, parent: &ApiContext, path: &[u8], command_line: &[u8], directory: &[u8], options: win32::LaunchOptions) -> Result<u32, String> {
        let child64 = win32::spawn::child_is64(path, &options)?;
        let helper = win32::spawn::is_helper(parent, child64, &options);
        if std::env::var_os("OTW_TRACE_THREADS").is_some() {
            for entry in options.environment.iter().flatten().filter(|e| e.starts_with("MOZ_") || e.starts_with("XRE_")) {
                eprintln!("[process]   {entry}");
            }
        }
        let parent_pid = parent.shared.borrow().pid;
        let mut child = win32::spawn::prepare(parent, path, command_line, directory, options, helper);
        let pid = child.pid;
        // It may end alone, should a block its call needs not be had (#366).
        crate::kernel::contain::host::on_ended(|pid, code| win32::spawn::ended_pid(pid, code, None));
        crate::kernel::contain::host::nested(pid);
        let name = String::from_utf8_lossy(path.rsplit(|&b| b == b'\\').next().unwrap_or(path)).into_owned();
        if std::env::var_os("OTW_TRACE_THREADS").is_some() {
            eprintln!("[process] {name} starts as process {pid:#x} alongside {parent_pid:#x}: {}", String::from_utf8_lossy(command_line));
        }
        NESTED_RUNNING.lock().unwrap_or_else(|p| p.into_inner()).insert(pid);
        let running = NestedThread(pid);
        std::thread::Builder::new()
            .name(format!("{name} {pid:#x}"))
            .stack_size(256 << 20)
            .spawn(move || {
                let _running = running;
                if child.helper {
                    win32::registry::set_read_only();
                }
                let shared = child.state();
                NestedLauncher::new().install(&shared);
                // The DLLs it imports are searched for there too (#2963).
                if !child.directory.is_empty() {
                    shared.borrow_mut().current_dir = child.directory.clone();
                }
                let code = match Vm::from_drive(&child.path, &child.command_line, shared.clone()) {
                    Ok(vm) => {
                        if !child.directory.is_empty() {
                            shared.borrow_mut().current_dir = child.directory.clone();
                        }
                        // Created suspended: it waits to be resumed once
                        // loaded (`SystemCalls::starting`).
                        match vm.run_owned(win32::spawn::Leftovers::Stop) {
                            Ok(result) => result.exit_code,
                            Err(error) => {
                                eprintln!("[process] {name} (process {pid:#x}) failed: {error}");
                                0xC000_0005
                            }
                        }
                    }
                    Err(StartError::Missing(missing)) => {
                        // A DLL it needs is missing: the message Windows
                        // shows, and the process ends with the status.
                        eprintln!("[process] {}: {}", missing.caption(&name), missing.text());
                        missing.status()
                    }
                    Err(StartError::Conflicting(why)) => {
                        eprintln!("[process] {name} (process {pid:#x}) did not start: {why}");
                        crate::kernel::link_base::STATUS_CONFLICTING_ADDRESSES
                    }
                    Err(error @ StartError::NoMemory(_)) => {
                        eprintln!("[process] {name} (process {pid:#x}) did not start: {error}");
                        crate::kernel::contain::NO_MEMORY
                    }
                    Err(error) => {
                        eprintln!("[process] {name} (process {pid:#x}) did not load: {error}");
                        win32::dlls::STATUS_DLL_NOT_FOUND
                    }
                };
                if std::env::var_os("OTW_TRACE_THREADS").is_some() {
                    eprintln!("[process] {name} (process {pid:#x}) exited with {code:#x}");
                }
                // An exception nobody handled ended it (#28): the report
                // was logged as it was made ("[werfault]").
                let _ = win32::werfault::take(pid);
                win32::registry::flush();
                win32::spawn::ended(&shared, code);
            })
            .map_err(|error| error.to_string())?;
        Ok(pid)
    }
}

#[cfg(all(test, feature = "std"))]
#[path = "vm_native_tests.rs"]
mod native_tests;

#[cfg(all(test, feature = "emulator"))]
#[path = "vm_memory_tests.rs"]
mod memory_tests;

#[cfg(all(test, feature = "std"))]
#[path = "vm_start_memory_tests.rs"]
mod start_memory_tests;

#[cfg(all(test, feature = "emulator"))]
#[path = "vm_requests_tests.rs"]
mod requests_tests;

#[cfg(all(test, feature = "emulator"))]
#[path = "vm_openwith_tests.rs"]
mod openwith_tests;

#[cfg(all(test, feature = "std"))]
#[path = "vm_link_base_tests.rs"]
mod link_base_tests;

#[cfg(all(test, feature = "std"))]
#[path = "vm_known_dll_tests.rs"]
mod known_dll_tests;

#[cfg(all(test, feature = "std"))]
#[path = "vm_system_files_tests.rs"]
mod system_files_tests;

#[cfg(all(test, feature = "std"))]
#[path = "vm_dll_directory_tests.rs"]
mod dll_directory_tests;

#[cfg(all(test, feature = "std", unix))]
#[path = "vm_module_files_tests.rs"]
mod module_files_tests;

#[cfg(all(test, feature = "std"))]
#[path = "vm_sxs_tests.rs"]
mod sxs_tests;

#[cfg(all(test, feature = "std"))]
#[path = "vm_loaded_tests.rs"]
mod loaded_tests;

#[cfg(all(test, feature = "std"))]
#[path = "vm_fonts_tests.rs"]
mod fonts_tests;

#[cfg(all(test, feature = "emulator"))]
#[path = "vm_fiber_tests.rs"]
mod fiber_tests;

#[cfg(all(test, feature = "std"))]
mod tests {
    use super::*;
    use crate::kernel::pe::{testing::{pe, pe_for_machine}, IMAGE_FILE_MACHINE_AMD64, IMAGE_FILE_MACHINE_ARM64};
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

    #[test]
    fn companion_modules_skips_x64_dlls_when_loading_an_arm64_program() {
        let arm64_exe = pe_for_machine(
            IMAGE_FILE_MACHINE_ARM64,
            true,
            false,
            &[("KERNEL32.dll", &["Sleep"]), ("MSVCP140.dll", &["_Thrd_yield"]), ("VCRUNTIME140.dll", &["memcpy"])],
            &[],
        );
        let x64_msvcp = pe_for_machine(
            IMAGE_FILE_MACHINE_AMD64,
            true,
            true,
            &[("VCRUNTIME140.dll", &["memcpy"])],
            &["_Thrd_yield"],
        );
        let arm64_msvcp = pe_for_machine(
            IMAGE_FILE_MACHINE_ARM64,
            true,
            true,
            &[("VCRUNTIME140.dll", &["memcpy"])],
            &["_Thrd_yield"],
        );
        let arm64_vcruntime = pe_for_machine(
            IMAGE_FILE_MACHINE_ARM64,
            true,
            true,
            &[("KERNEL32.dll", &["RtlUnwindEx"])],
            &["memcpy"],
        );
        let c = drive(
            "arm64-companions",
            &[
                ("Program Files/App/App.exe", arm64_exe.clone()),
                ("Program Files/App/MSVCP140.dll", x64_msvcp),
                ("Program Files/App/VCRUNTIME140.dll", vcruntime140(true)),
                ("WINDOWS/SYSTEM32/MSVCP140.dll", arm64_msvcp),
                ("WINDOWS/SYSTEM32/VCRUNTIME140.dll", arm64_vcruntime),
            ],
        );
        let main = PeImage::parse(arm64_exe).unwrap();
        let found = companion_modules(&c.0.join("Program Files/App/App.exe"), &main);
        let places: Vec<String> = found
            .iter()
            .map(|(name, path, bytes)| {
                let parsed = PeImage::parse(bytes.clone()).unwrap();
                assert_eq!(parsed.machine, IMAGE_FILE_MACHINE_ARM64);
                format!("{name} {}", path.parent().unwrap().file_name().unwrap().to_string_lossy())
            })
            .collect();
        assert_eq!(places, ["MSVCP140.dll SYSTEM32", "VCRUNTIME140.dll SYSTEM32"]);
    }

    /// A non-sentinel `svc #1` in an ARM64 program (kept here, not in the
    /// kernel: it runs the program through the vm and win32 layers).
    #[test]
    fn non_sentinel_svc_1_returns_invalid_system_service_without_stopping() {
        let mut pe = crate::win32::spawn::stub_program_arm64_for("ExitProcess", 3);
        // Point PE32+ AddressOfEntryPoint (0x58 + 16 = 0x68) to RVA 0x1100 (file offset 0x300),
        // past the import table, then branch back to RVA 0x1000 (`ExitProcess` stub).
        pe[0x68..0x6C].copy_from_slice(&0x1100u32.to_le_bytes());
        let code: [u32; 4] = [
            0xD280_0000, // 0x1100: mov x0, #0
            0xD280_0588, // 0x1104: mov x8, #0x2c (NtTerminateProcess if X8 were used)
            0xD400_0021, // 0x1108: svc #1 (non-sentinel)
            0x17FF_FFBD, // 0x110c: b 0x1000 (calls ExitProcess(w0))
        ];
        for (i, word) in code.iter().enumerate() {
            let off = 0x300 + i * 4;
            pe[off..off + 4].copy_from_slice(&word.to_le_bytes());
        }
        let image = crate::kernel::pe::PeImage::parse(pe).expect("parse synthetic ARM64 PE");
        let shared = std::rc::Rc::new(std::cell::RefCell::new(crate::win32::SharedState::default()));
        let vm = crate::vm::Vm::with_modules_shared(
            vec![("SVC1.EXE".to_owned(), image)],
            shared,
            "SVC1.EXE".to_owned(),
        )
        .expect("map synthetic ARM64 PE");
        let result = vm.run().expect("run synthetic ARM64 PE");
        assert_eq!(result.exit_code, 0xC000_001C);
    }

    /// A stub program (`spawn::stub_program*`, whose entry jumps to
    /// `KERNEL32!ExitProcess`) with `code` at RVA 0x1100 as its entry
    /// point, run to its end.
    fn run_entry_code(mut pe: Vec<u8>, code: &[(usize, &[u8])], name: &str) -> Result<crate::kernel::cpu::RunResult, String> {
        // AddressOfEntryPoint (PE32 and PE32+ alike): RVA 0x1100.
        pe[0x68..0x6C].copy_from_slice(&0x1100u32.to_le_bytes());
        for (rva, bytes) in code {
            let at = 0x200 + rva - 0x1000;
            pe[at..at + bytes.len()].copy_from_slice(bytes);
        }
        let image = crate::kernel::pe::PeImage::parse(pe).map_err(|e| e.to_string())?;
        let shared = std::rc::Rc::new(std::cell::RefCell::new(crate::win32::SharedState::default()));
        let vm = Vm::with_modules_shared(vec![(name.to_owned(), image)], shared, name.to_owned()).map_err(|e| e.to_string())?;
        vm.run().map_err(|e| e.to_string())
    }

    /// The 32-bit stub program importing `KERNEL32!ExitProcess`,
    /// `CreateThread` and `Sleep`, at IAT slots 0x4010D0, 0x4010D4 and
    /// 0x4010D8.
    fn stub32_with_threads() -> Vec<u8> {
        let mut pe = crate::win32::spawn::stub_program_for("ExitProcess", 2);
        let put32 = |pe: &mut Vec<u8>, rva: usize, value: u32| pe[0x200 + rva - 0x1000..][..4].copy_from_slice(&value.to_le_bytes());
        // Hint/name entries: ExitProcess's stays at 0x1060.
        pe[0x2A2..0x2A2 + 13].copy_from_slice(b"CreateThread\0");
        pe[0x2B2..0x2B2 + 6].copy_from_slice(b"Sleep\0");
        // The lookup table at 0x10C0, the IAT at 0x10D0.
        for table in [0x10C0, 0x10D0] {
            for (index, name) in [0x1060, 0x10A0, 0x10B0, 0].into_iter().enumerate() {
                put32(&mut pe, table + 4 * index, name);
            }
        }
        put32(&mut pe, 0x1010, 0x10C0);
        put32(&mut pe, 0x1010 + 16, 0x10D0);
        pe
    }

    /// #436: `__fastfail(2)` (`int 0x29`, the code in ECX) in a 32-bit
    /// program ends it at once with STATUS_STACK_BUFFER_OVERRUN; the SEH
    /// handler it registered first is not asked (it would exit with 7),
    /// and the code after the `int` never runs (it would exit with 1).
    /// The runner had stopped with "unhandled CPU interrupt 41".
    #[test]
    fn fast_fail_ends_a_32_bit_program_with_stack_buffer_overrun_and_no_handler() {
        let main: &[u8] = &[
            0x68, 0x80, 0x11, 0x40, 0x00, // push handler (0x401180)
            0x64, 0xFF, 0x35, 0, 0, 0, 0, // push dword fs:[0]
            0x64, 0x89, 0x25, 0, 0, 0, 0, // mov fs:[0], esp
            0xB9, 0x02, 0, 0, 0, // mov ecx, 2 (FAST_FAIL_STACK_COOKIE_CHECK_FAILURE)
            0xCD, 0x29, // int 0x29
            0x6A, 0x01, 0xFF, 0x15, 0x50, 0x10, 0x40, 0x00, // ExitProcess(1)
        ];
        // The handler: ExitProcess(7).
        let handler: &[u8] = &[0x6A, 0x07, 0xFF, 0x15, 0x50, 0x10, 0x40, 0x00];
        let pe = crate::win32::spawn::stub_program_for("ExitProcess", 2);
        let result = run_entry_code(pe, &[(0x1100, main), (0x1180, handler)], "FF32.EXE").expect("a fast fail ends the process");
        assert_eq!(result.exit_code, 0xC000_0409);
    }

    /// #436: a fast fail on a program's first thread ends the process
    /// while another thread of it spins (`jmp $`): its other threads stop.
    #[test]
    fn fast_fail_on_the_first_thread_stops_the_others() {
        let main: &[u8] = &[
            0x6A, 0x00, 0x6A, 0x00, 0x6A, 0x00, // thread id, flags, parameter: 0
            0x68, 0x40, 0x11, 0x40, 0x00, // start: 0x401140
            0x6A, 0x00, 0x6A, 0x00, // stack size, attributes
            0xFF, 0x15, 0xD4, 0x10, 0x40, 0x00, // CreateThread
            0xB9, 0x05, 0, 0, 0, // mov ecx, 5 (FAST_FAIL_INVALID_ARG)
            0xCD, 0x29, // int 0x29
            0x6A, 0x01, 0xFF, 0x15, 0xD0, 0x10, 0x40, 0x00, // ExitProcess(1)
        ];
        let spin: &[u8] = &[0xEB, 0xFE]; // jmp $
        let result = run_entry_code(stub32_with_threads(), &[(0x1100, main), (0x1140, spin)], "FFMAIN.EXE").expect("a fast fail ends the process");
        assert_eq!(result.exit_code, 0xC000_0409);
    }

    /// #436: a fast fail on another thread ends the whole process, its
    /// first thread (sleeping in a loop) included.
    #[test]
    fn fast_fail_on_another_thread_ends_the_process() {
        let main: &[u8] = &[
            0x6A, 0x00, 0x6A, 0x00, 0x6A, 0x00, 0x68, 0x40, 0x11, 0x40, 0x00, 0x6A, 0x00, 0x6A, 0x00,
            0xFF, 0x15, 0xD4, 0x10, 0x40, 0x00, // CreateThread(0x401140)
            0x6A, 0x01, 0xFF, 0x15, 0xD8, 0x10, 0x40, 0x00, // Sleep(1)
            0xEB, 0xF6, // and again
        ];
        let worker: &[u8] = &[
            0xB9, 0x02, 0, 0, 0, // mov ecx, 2
            0xCD, 0x29, // int 0x29
            0x6A, 0x01, 0xFF, 0x15, 0xD0, 0x10, 0x40, 0x00, // ExitProcess(1)
        ];
        let result = run_entry_code(stub32_with_threads(), &[(0x1100, main), (0x1140, worker)], "FFTHREAD.EXE").expect("a fast fail ends the process");
        assert_eq!(result.exit_code, 0xC000_0409);
    }

    /// #436: the same in a 64-bit program (the code in RCX).
    #[test]
    fn fast_fail_ends_a_64_bit_program_with_stack_buffer_overrun() {
        let main: &[u8] = &[
            0xB9, 0x02, 0, 0, 0, // mov ecx, 2
            0xCD, 0x29, // int 0x29
            0xB9, 0x01, 0, 0, 0, // mov ecx, 1
            0xE9, 0xEF, 0xFE, 0xFF, 0xFF, // jmp 0x401000 (ExitProcess(1))
        ];
        let pe = crate::win32::spawn::stub_program_x64_for("ExitProcess", 2);
        let result = run_entry_code(pe, &[(0x1100, main)], "FF64.EXE").expect("a fast fail ends the process");
        assert_eq!(result.exit_code, 0xC000_0409);
    }

    /// #436: ARM64's `__fastfail` is `brk #0xF003` (the code in X0): the
    /// same end, where any other `brk` is a breakpoint exception.
    #[test]
    fn fast_fail_ends_an_arm64_program_with_stack_buffer_overrun() {
        let words: [u32; 4] = [
            0xD280_0040, // mov x0, #2
            0xD43E_0060, // brk #0xf003
            0xD280_0020, // mov x0, #1
            0x17FF_FFBD, // b 0x1000 (ExitProcess(1))
        ];
        let main: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        let pe = crate::win32::spawn::stub_program_arm64_for("ExitProcess", 2);
        let result = run_entry_code(pe, &[(0x1100, &main)], "FFA64.EXE").expect("a fast fail ends the process");
        assert_eq!(result.exit_code, 0xC000_0409);
    }
}
