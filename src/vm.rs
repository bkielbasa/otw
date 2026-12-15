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

    #[cfg(feature = "emulator")]
    /// Execute the program until it calls `ExitProcess` or the CPU reports
    /// an error.
    pub fn run(&self) -> Result<RunResult, RunError> {
        if self.api_ctx.shared.borrow().pid == 1 {
            win32::spawn::new_run();
        }
        let syscalls = Rc::new(self.api_ctx.clone());
        let result = if self.image.main().is_arm64() {
            cpu_arm64::run_arm64(&self.image, syscalls, None)
        } else {
            cpu::run(&self.image, syscalls, None)
        };
        win32::registry::flush();
        result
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
                Ok(parsed) if parsed.is64 != image.is64 || parsed.machine != image.machine => None,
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

pub use crate::win32::spawn::{builtin_program, builtin_program_for, stub_program, stub_program_for};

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
        // (A sandbox's restricted token is not what the program is read
        // with: Windows maps the image for the process that creates it.)
        let mut token = shared.borrow().token.clone();
        token.limits = Default::default();
        let host = win32::crt::resolve_as(&token, path, win32::security::FileOp::Read).map_err(|code| match code {
            5 => String::from("Access is denied."),
            _ => String::from("not on drive C:"),
        })?;
        let file = String::from_utf8_lossy(path.rsplit(|&b| b == b'\\').next().unwrap_or(path)).to_ascii_uppercase();
        let directory = shared.borrow().current_dir.clone();
        let bytes = match builtin_program_for(&file, command_line, &directory) {
            Some(bytes) => bytes,
            None => fs::read(&host).map_err(|error| error.to_string())?,
        };
        // A .NET program for any CPU runs as a 64-bit one, as on Windows.
        let bytes = crate::kernel::clrimage::as_x64_program(&bytes).unwrap_or(bytes);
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
        std::thread::Builder::new()
            .name(format!("{name} {pid:#x}"))
            .stack_size(256 << 20)
            .spawn(move || {
                if child.helper {
                    win32::registry::set_read_only();
                }
                let shared = child.state();
                NestedLauncher::new().install(&shared);
                let code = match Vm::from_drive(&child.path, &child.command_line, shared.clone()) {
                    Ok(vm) => {
                        if !child.directory.is_empty() {
                            shared.borrow_mut().current_dir = child.directory.clone();
                        }
                        // Created suspended: it waits to be resumed once
                        // loaded (`SystemCalls::starting`).
                        match vm.run() {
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
                    Err(error) => {
                        eprintln!("[process] {name} (process {pid:#x}) did not load: {error}");
                        win32::dlls::STATUS_DLL_NOT_FOUND
                    }
                };
                if std::env::var_os("OTW_TRACE_THREADS").is_some() {
                    eprintln!("[process] {name} (process {pid:#x}) exited with {code:#x}");
                }
                win32::registry::flush();
                win32::spawn::ended(&shared, code);
            })
            .map_err(|error| error.to_string())?;
        Ok(pid)
    }
}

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
}
