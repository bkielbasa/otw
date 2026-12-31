//! The state all of a process's Win32 layers share.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Where USER objects' numbers begin (`SharedState::alloc_user_handle`).
pub const USER_HANDLES: u32 = 0x0050_0000;

/// A FindFirstFile search: the folder's matching entries, listed once
/// when it starts (listing again for each FindNextFile made a big folder
/// on an NTFS drive take minutes), and how far the program got.
#[derive(Clone, Debug)]
pub struct FindSearch {
    pub entries: Vec<(Vec<u8>, std::fs::Metadata)>,
    pub next: usize,
    /// Each entry's FILE_ATTRIBUTE_* flags, 8.3 name (empty: none other
    /// than its name) and reparse tag (0: none), as far as they were found
    /// (#772, #773, #1680).
    pub details: Vec<(u32, String, u32)>,
}

/// An open file of a process's handle table (`SharedState::files`): one
/// host file, shared (not copied) with what else holds the same Windows
/// file object: the entry published for another process to duplicate the
/// handle out of this one (`ipc::export`, #1429), and that process's copy
/// (`kobj::Object::File`). A host file per open guest file, not two
/// (#1500); and the copies share one position, as DuplicateHandle's do
/// on Windows (one file object).
///
/// The flag: a folder the guest opened to write (CreateFile with
/// FILE_FLAG_BACKUP_SEMANTICS and GENERIC_WRITE), which the host holds
/// open for reading only (it opens no directory to write) but which
/// answers as a handle with write access (#1854); its copies too.
#[derive(Clone, Debug)]
pub struct SharedFile(std::sync::Arc<std::fs::File>, bool);

impl SharedFile {
    /// The host file itself, for another holder of the same file object.
    pub fn shared(&self) -> std::sync::Arc<std::fs::File> {
        self.0.clone()
    }

    /// This one, a folder opened to write (#1854).
    pub fn folder_to_write(self) -> SharedFile {
        SharedFile(self.0, true)
    }

    /// Whether this is a folder opened to write (#1854).
    pub fn is_folder_to_write(&self) -> bool {
        self.1
    }
}

impl From<std::fs::File> for SharedFile {
    fn from(file: std::fs::File) -> SharedFile {
        SharedFile(std::sync::Arc::new(file), false)
    }
}

impl From<std::sync::Arc<std::fs::File>> for SharedFile {
    fn from(file: std::sync::Arc<std::fs::File>) -> SharedFile {
        SharedFile(file, false)
    }
}

impl std::ops::Deref for SharedFile {
    type Target = std::fs::File;
    fn deref(&self) -> &std::fs::File {
        &self.0
    }
}

impl std::io::Read for SharedFile {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        std::io::Read::read(&mut &*self.0, buffer)
    }
}

impl std::io::Write for SharedFile {
    fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
        std::io::Write::write(&mut &*self.0, buffer)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        std::io::Write::flush(&mut &*self.0)
    }
}

impl std::io::Seek for SharedFile {
    fn seek(&mut self, from: std::io::SeekFrom) -> std::io::Result<u64> {
        std::io::Seek::seek(&mut &*self.0, from)
    }
}

/// State shared between API handlers, the CPU backend and the host GUI.
#[derive(Debug)]
pub struct SharedState {
    pub gui: GuiState,
    /// The state of the DLL families outside the core, by type
    /// (`dlls::Ext`, #401).
    pub ext: dlls::Ext,
    /// A 64-bit process (see [`x64`]).
    pub x64: bool,
    /// An ARM64 (`0xAA64`) 64-bit process.
    pub arm64: bool,
    /// The machine is an ARM64 one ([`SharedState::native_machine`]): the
    /// aarch64 kernel's, where an x86 program runs under the interpreter
    /// as Windows on ARM runs one under WOW64's emulation (#1339), or an
    /// ARM64 program's when OTW runs hosted.
    pub native_arm64: bool,
    /// A 32-bit process whose image is large address aware: 4 GiB, as
    /// under WOW64, with its system DLLs' handles below 2 GiB (#250).
    pub large_address_aware: bool,
    /// The stack sizes its header asks for (SizeOfStackReserve and
    /// SizeOfStackCommit): the defaults of its threads and fibers (#2587).
    pub stack: crate::kernel::stack::Header,
    /// A 32-bit program that needs Windows NT: told Windows 10
    /// (`unicode::needs_nt`).
    pub needs_nt: bool,
    /// Started by a program for Windows NT (a 64-bit one, or a 32-bit one
    /// under WOW64): a built-in program it runs as from `SYSTEM` (the 64-bit
    /// System32) is the x86-64 kind (`spawn::builtin_program_for`, #535).
    pub started_by_nt: bool,
    /// How many processors run the process's threads at the same time
    /// (see [`processor_count`]): 1 where they take turns, the machine's
    /// on the bare-metal kernel, which gives each thread a task of its own
    /// (#468), and the host's (at most 8) under the runner with
    /// `OTW_PARALLEL_THREADS` (#435); [`machine_processors`] to start with.
    pub processors: u32,
    /// The newest Windows the program's manifest says it supports
    /// (`<supportedOS>`): what GetVersionEx and VerifyVersionInfo tell it
    /// (`unicode::compat_version`).
    pub supported_os: Option<crate::kernel::resources::SupportedOs>,
    /// Visual styles: whether the program uses comctl32 6 and sees OTW's
    /// built-in theme (`theme`).
    pub uxtheme: theme::State,
    pub heap_next: u32,
    /// The counter of the numbers that are no kernel handle (`alloc_handle`).
    pub next_handle: u32,
    /// The values of its kernel handles: handed out, closed and handed
    /// out again (#1466, `handle_values`).
    pub kernel_handles: handle_values::KernelHandles,
    /// Kernel handle values an object lives at in a table the process's
    /// own state does not have (a leaf's: a socket), or that a holder of
    /// OTW's keeps past a close (a registered or thread-pool wait's object,
    /// a network watch's event, #1480): not handed out again while here
    /// (`handle_values`).
    pub pinned: handle_values::Pins,
    /// The stand-in handles OTW handed out (#1383): handles with no object
    /// in a table of OTW's behind them, by what they stand for (an
    /// event of the one-thread KERNEL32, a socket...). A wait counts one as
    /// signalled; CloseHandle takes it out (`handles`).
    pub stand_ins: std::collections::BTreeMap<u32, &'static str>,
    pub registered_messages: u32,
    pub last_error: u32,
    /// Win95 offers 64 per-process thread-local storage slots. `None` means
    /// the slot has not been allocated by `TlsAlloc`.
    pub tls_slots: Vec<Option<u32>>,
    pub crt: CrtGlobals,
    /// MSVCRT's wide start-up variables (made when first asked for).
    pub msvcrt: msvcrt::WideGlobals,
    pub heap: GuestHeap,
    pub gdi: crate::win32::gdi::GdiState,
    /// Host files opened by CreateFileA/_lopen/fopen, keyed by guest handle.
    pub files: HashMap<u32, SharedFile>,
    /// This process's own handles (files, processes, threads: not `kobj`'s,
    /// whose marks `kobj` keeps) marked inheritable: by SECURITY_ATTRIBUTES,
    /// an Open call's or DuplicateHandle's bInheritHandle, or
    /// SetHandleInformation. A child started with bInheritHandles gets
    /// these, at their numbers, and no others of its own (#298, #299).
    pub own_inheritable: std::collections::HashSet<u32>,
    /// Process start (GetProcessTimes' creation time).
    pub started: std::time::Instant,
    pub crt_tables: crate::win32::crt::CrtTables,
    pub ucrt: ucrt::State,
    pub nt: nt::State,
    /// NT keyed events and the releases kept for their keys.
    pub keyed: keyed::State,
    pub nt6: nt6::State,
    /// Raw input's records, the pointer's frames, gestures (#1612).
    pub rawinput: crate::win32::rawinput::State,
    pub seh: seh64::State,
    /// Fonts the program added (AddFontResourceEx, AddFontMemResourceEx).
    pub ttfont: ttfont::State,
    /// The fonts edit controls measured (#1117).
    pub edit_fonts: crate::win32::edit_fonts::EditFonts,
    /// Each DC's path (BeginPath).
    pub gdipath: gdipath::State,
    pub vmem: vmem::State,
    pub env: env::State,
    /// A floating-point result the CPU backend must load into ST(0).
    pub fpu_result: Option<f64>,
    /// Global atoms (GlobalAddAtomA).
    pub global_atoms: Vec<String>,
    /// Paths of open file handles, for GetFileTime and friends.
    pub file_paths: HashMap<u32, Vec<u8>>,
    /// The access of open file handles that were given one (#1400:
    /// `sync::access::file_of`). A file handle not here has every right.
    pub file_access: HashMap<u32, u32>,
    /// Open files given a time of -1 (SetFileTime, FILE_BASIC_INFORMATION):
    /// the times this handle's own writes leave as they are (#752).
    pub kept_times: HashMap<u32, crate::win32::kernel32::KeptTimes>,
    /// Sizes of resources located by FindResourceA.
    pub resource_sizes: HashMap<u32, u32>,
    /// The files loaded as data files (LoadLibraryEx, #2420).
    pub data_files: crate::win32::datafile::Loaded,
    /// How many times each DLL is loaded (#2451).
    pub module_refs: crate::win32::modrefs::Refs,
    /// The DLLs that were unloaded (#2599).
    pub unloaded: crate::win32::unload::Unloaded,
    /// Which DLLs are being told of a thread or of the process's end
    /// (#2620).
    pub dll_notices: crate::win32::dll_notices::Notices,
    /// Open FindFirstFileA searches: (directory, pattern, next index).
    pub finds: HashMap<u32, FindSearch>,
    /// Guest address of the IMalloc object returned by CoGetMalloc.
    pub imalloc: u32,
    /// UIAutomationCore's two reserved values, once asked for: the mixed
    /// attribute value and the not-supported value (#457).
    pub uia_reserved: [u32; 2],
    /// Guest address of the running object table object.
    pub rot: u32,
    /// The C++ exceptions of a 32-bit process's threads.
    pub cxx32: crate::win32::cxx::Cxx32,
    /// The IDataObject returned by OleGetClipboard in this process.
    pub clipboard_object: u32,
    /// System clipboard contents (kept across process launches).
    pub clipboard: crate::win32::clipboard::Clipboard,
    /// Functions handed out by GetProcAddress for Rust-backed DLLs, indexed
    /// by dynamic thunk slot: (dll, name).
    pub dynamic_imports: Vec<(String, String)>,
    /// The same, as calls resolve them (`ApiContext::resolve`): the DLL
    /// (a system service's as NTDLL's) and the function's import name,
    /// made once per slot rather than copied on every call (#394).
    pub dynamic_resolved: Vec<std::rc::Rc<(String, ImportName)>>,
    /// `dynamic_imports` by (lower-case DLL, name).
    pub dynamic_index: HashMap<(String, String), usize>,
    /// The one address of each system function (#2530).
    pub sysaddr: crate::win32::sysaddr::State,
    /// UTF-16 strings handed out once per process (GetCommandLineW).
    pub wide_strings: HashMap<String, u32>,
    /// The process's command line whole (GetCommandLineW's, #726); the
    /// code page's form of it is at `ApiContext::command_line_va`. Empty
    /// for code run without an image (that form is then all there is).
    pub command_line: String,
    /// The program's SetUnhandledExceptionFilter function.
    pub unhandled_filter: u64,
    /// The process's error mode (SetErrorMode): SEM_NOGPFAULTERRORBOX
    /// keeps UnhandledExceptionFilter from reporting a crash (#310).
    pub error_mode: u32,
    /// What may be asked of the user if it cannot start (#2969).
    pub start: crate::win32::dlls::StartQuestions,
    /// The program's own guest path (GetModuleFileName), when known.
    pub program_path: Vec<u8>,
    /// Its AppUserModelID (`SetCurrentProcessExplicitAppUserModelID`).
    pub app_user_model_id: Option<String>,
    /// File mapping objects: handle to (file handle or 0, size).
    pub file_mappings: HashMap<u32, (u32, u32)>,
    /// Their page protection (PAGE_READONLY…), for CreateDIBSection (#1367).
    pub file_mapping_protect: HashMap<u32, u32>,
    /// The file mappings made with SEC_IMAGE: their views show the file
    /// as an executable image (sections at their addresses), not as it is
    /// on disk.
    pub image_mappings: std::collections::HashSet<u32>,
    /// Mapped views: address to (mapping handle, offset, size).
    pub mapped_views: HashMap<u32, (u32, u32, u32)>,
    /// The mappings of files and their views, and what the views wrote
    /// (#1369).
    pub mapped_files: crate::win32::mapped_file::State,
    /// The contents of mappings backed by the paging file (no file),
    /// as of the last view unmapped or synchronised.
    pub section_bytes: HashMap<u32, Vec<u8>>,
    /// How many more times DuplicateHandle gave such a mapping's handle
    /// as its own copy (its bytes are kept by handle, so a copy is the
    /// same value): a CloseHandle of it closes one of them, the last the
    /// mapping (#1463).
    pub section_copies: HashMap<u32, u32>,
    /// The large and small system image lists (SHGetFileInfo).
    pub system_image_lists: [u32; 2],
    /// Class objects registered with CoRegisterClassObject.
    pub class_objects: Vec<crate::win32::com::ClassObject>,
    /// The objects CoSetState keeps, by thread.
    pub com_state: HashMap<u32, u64>,
    /// Each thread's DPI awareness context (a pseudo-handle, -1 to -5)
    /// SetThreadDpiAwarenessContext gave it; a thread not here has the
    /// process's, per monitor v2 (-4).
    pub dpi_contexts: HashMap<u32, i32>,
    /// Shell folder and item enumeration objects, by guest address.
    pub shell_folders: HashMap<u32, shellfolder::Folder>,
    pub shell_enumerations: HashMap<u32, shellfolder::Enumeration>,
    pub desktop_folder: u32,
    /// System calls run as jobs (see `jobs`).
    pub jobs: jobs::JobState,
    /// Threads and synchronisation objects.
    pub sync: sync::SyncState,
    /// Starts programs for CreateProcess.
    pub launcher: LauncherSlot,
    /// The process id (`tid::first_program` for the headless runner's
    /// first program, one that differs from run to run; processes started to run
    /// alongside it get their own). In OTW's unit tests each new state
    /// is a process of its own ([`test_process`]).
    pub pid: u32,
    /// The process a unit test's new state was made as ([`test_process`]),
    /// ended with it; 0 outside the unit tests.
    #[cfg(any(test, feature = "testing"))]
    test_process: u32,
    /// Its parent's helper (`spawn::is_helper`): headless input scripts
    /// and idle exits are not its own.
    pub helper: bool,
    /// Its standard input, output and error handles (0: the console's, or
    /// none when `std_none` says so).
    pub std_handles: [u32; 3],
    /// Its standard handles are its parent's duplicated, which only a
    /// console program keeps (`console_base::process_starting`, #1209).
    pub std_handles_duplicated: bool,
    /// Its standard handles were given (STARTF_USESTDHANDLES): a console
    /// of its own at its start keeps them (#1224).
    pub std_given: bool,
    /// The show command its STARTUPINFO gave it (STARTF_USESHOWWINDOW's
    /// wShowWindow: CreateProcess's, ShellExecute's nShow or its
    /// shortcut's, #1829): what GetStartupInfo says and ShowWindow's
    /// SW_SHOWDEFAULT does. `None`: none.
    pub startup_show: Option<u16>,
    /// The path of the shortcut it was started from (STARTUPINFO's lpTitle
    /// with STARTF_TITLEISLINKNAME, #1845), and where GetStartupInfoA and
    /// W put it in its memory (0: not yet).
    pub startup_link: Option<String>,
    pub startup_link_va: [u32; 2],
    /// STARTUPINFO's cbReserved2/lpReserved2 bytes its parent gave it: the
    /// C runtime's descriptors (`ucrt::inherit`, #2145), and where
    /// GetStartupInfo put them in its memory (0: not yet).
    pub startup_crt_block: Option<Vec<u8>>,
    pub startup_crt_block_va: u32,
    /// No standard handle (Windows' NULL; its `std_handles` 0): GetStdHandle
    /// answers NULL and the value (-10, -11, -12) is no handle. Its parent
    /// gave it none (#1224), SetStdHandle NULL, or CloseHandle of the value
    /// closed it (#1231); a handle SetStdHandle gives, or a console got
    /// (AllocConsole, AttachConsole), takes its place.
    pub std_none: [bool; 3],
    /// The standard handles that were none when the program started: the
    /// C runtime's descriptors 0, 1 and 2 have no handle for good
    /// (`_get_osfhandle` and `_fileno` -2, `_write` EBADF), a console got
    /// later or not (`std1209.c`'s "the C runtime", #1224).
    pub crt_no_std: [bool; 3],
    /// The console's standard handles (`console_base::STD_HANDLES`, what
    /// GetStdHandle answers) closed by CloseHandle of the handle: GetStdHandle
    /// still answers it, but it and the value are no handle (#1244).
    pub console_std_closed: [bool; 3],
    /// The console's standard handles (-10, -11, -12 themselves) made
    /// not inheritable (SetHandleInformation); inheritable at first.
    pub std_not_inherited: [bool; 3],
    /// The token for the program being started instead of this process's
    /// (ShellExecute after the user agreed to elevate it).
    pub pending_token: Option<security::Token>,
    /// The thread making the current call (whose impersonation token
    /// access checks use).
    pub current_thread: u32,
    /// The threads of a 32-bit process that turned the file system
    /// redirector off (Wow64DisableWow64FsRedirection, `crt::wow64_path`).
    pub fs_redirection_off: std::collections::BTreeSet<u32>,
    /// The threads whose current call is OTW's own (not the program's):
    /// an A function such a call reaches takes and gives paths in UTF-8,
    /// OTW's own form, not in the code page (`crt::PathText`, #706).
    pub utf8_paths: Vec<u32>,
    /// SetFileApisToOEM was called (and not undone by SetFileApisToANSI):
    /// the process's A file functions take and give paths in the OEM code
    /// page rather than the ANSI one; AreFileApisANSI says FALSE (#1852).
    pub file_apis_oem: bool,
    /// The id of the process's first thread: system-wide, as every thread
    /// id (`tid`), set as the process starts (1 for code run without a
    /// runner, such as unit tests).
    pub main_thread: u32,
    /// The functions OTW lacks that the process called, stubbed
    /// (`OTW_STUB_MISSING`), with how often: told as it ends (`stubs`).
    pub stubbed: std::collections::BTreeMap<String, u64>,
    /// Low jumps to a 64-bit program's code above 4 GiB, which the 32-bit
    /// subsystem keeps and calls in their place (`x64::code`, #280).
    pub code_thunks: x64::Thunks,
    /// The upper halves of a 64-bit program's data values on their way
    /// through the subsystem (`x64::whole_arg`, #283).
    pub wide_data: x64::WideData,
    /// The waits (RegisterWaitForSingleObject) and timers registered (`waits`, `workers`).
    pub waits: std::collections::HashSet<u32>,
    /// Waits UnregisterWaitEx(INVALID_HANDLE_VALUE) has stopped and still
    /// waits for the thread of (a call made again after the caller came
    /// off the CPU goes on waiting: #124).
    pub waits_stopping: std::collections::HashSet<u32>,
    /// Timer queues and their timers (`workers`, #309).
    pub timer_queues: workers::Queues,
    /// The stacks lent to threads while they run a callback (#2595).
    pub callback_stacks: crate::win32::callback_stacks::Stacks,
    /// Pipes, sections and completion ports of this process.
    pub ipc: ipc::State,
    /// What confines this process (jobs, desktop, mitigations), as last
    /// looked up (`sandbox`).
    pub sandbox: sandbox::Local,
    /// What the process tells the others of itself, its heartbeat and
    /// toolhelp snapshots (`procs`).
    pub procs: procs::Local,
    /// The program asked Windows to restart (ExitWindowsEx).
    pub restart_requested: bool,
    /// The current directory (a guest path such as `C:\\WINDOWS`).
    pub current_dir: Vec<u8>,
    /// Its PEB's ProcessParameters as OTW made them (`procparams`, #1999).
    pub process_parameters: procparams::State,
    /// Who the process runs as (`security`): its parent's, or the
    /// logged-on user's for a program the shell starts.
    pub token: security::Token,
}

/// The process a unit test's new state is: one of its own, which the
/// kernel knows and runs, and which ends when the state goes (None
/// outside the unit tests: the first program, `tid::first_program`).
///
/// The tests run side by side in one host process, and the kernel's
/// tables are one for all of them: open files' share modes and locks,
/// objects shared by handle, scripted input, windows, all keyed by
/// process. As process 1, every test's state was the same process, and
/// one test's CloseHandle let go of another's share mode and lock of the
/// same handle number, one test's script was another's, and a test
/// ending process 1 ended them all (#1096).
#[cfg(any(test, feature = "testing"))]
fn test_process() -> Option<u32> {
    crate::unit_tests().then(|| crate::win32::kobj::with(|k| k.new_pid(0, false)))
}

/// A unit test's state ends its process with it ([`test_process`]): its
/// windows, files, locks and sounds go, and its window handles' slot is
/// free again.
///
/// A test that made it another process (`pid` set to a new one, as the
/// spawn tests' parent is) leaves that process running, but the files
/// the state holds close with it all the same: their share modes and
/// byte-range locks go too. Left in the kernel-wide tables, which key a
/// file by its host device and inode (`shares::key`), they outlived the
/// file once the test's folder was removed, and the host gave the inode
/// to a file another test made next: its CreateFile was refused as a
/// sharing violation (#1297). What it published for other processes to
/// duplicate out of it goes with it as well, each open file's own host
/// file there among it (#1493).
#[cfg(any(test, feature = "testing"))]
impl Drop for SharedState {
    fn drop(&mut self) {
        // Its views' files' caches go with it (#1401: kept, one named a
        // file by an inode the host gives another test's file next).
        if self.pid != 0 {
            crate::win32::sync::forget_thread_descriptions(self.pid);
            crate::win32::mapped_file::process_ended(self.pid);
            // What it published for other processes to duplicate out of
            // it (#1429) names the handles of this state, which go with
            // it: each open file's own host file among them (#1493: left,
            // a test that ended with files open kept one host descriptor
            // per file for the rest of the run, about 220 by the end).
            crate::win32::kobj::exported::forget_process(self.pid);
        }
        if self.pid != self.test_process && self.pid != 0 {
            let pid = self.pid;
            for &handle in self.files.keys() {
                crate::win32::locks::with(|locks| locks.release(pid, Some(handle)));
                crate::win32::shares::release(pid, Some(handle));
            }
            crate::win32::shares::with(|s| s.let_go_all(pid));
        }
        if self.test_process != 0 {
            let pid = self.test_process;
            // (Closing its handles as a process's end does, `ended_pid`:
            // `kobj`'s files and mappings of it go too, #1493.)
            crate::win32::kobj::with(|k| {
                k.end(pid, 0);
                k.close_all(pid);
            });
        }
    }
}

impl Default for SharedState {
    fn default() -> Self {
        #[cfg(any(test, feature = "testing"))]
        let test_process = test_process();
        #[cfg(not(any(test, feature = "testing")))]
        let test_process: Option<u32> = None;
        Self {
            gui: GuiState::default(),
            ext: dlls::Ext::default(),
            x64: false,
            arm64: false,
            native_arm64: Self::KERNEL_ARM64,
            large_address_aware: false,
            stack: Default::default(),
            needs_nt: false,
            started_by_nt: false,
            processors: machine_processors(),
            supported_os: None,
            uxtheme: theme::State::default(),
            heap_next: HEAP_BASE,
            next_handle: 0x200,
            kernel_handles: handle_values::KernelHandles::default(),
            pinned: handle_values::Pins::default(),
            stand_ins: std::collections::BTreeMap::new(),
            registered_messages: 0xC000,
            last_error: 0,
            tls_slots: vec![None; 64],
            crt: CrtGlobals::default(),
            msvcrt: msvcrt::WideGlobals::default(),
            heap: GuestHeap::default(),
            gdi: crate::win32::gdi::GdiState::default(),
            files: HashMap::new(),
            own_inheritable: std::collections::HashSet::new(),
            started: std::time::Instant::now(),
            crt_tables: crate::win32::crt::CrtTables::default(),
            ucrt: ucrt::State::default(),
            nt: nt::State::default(),
            keyed: keyed::State::default(),
            nt6: nt6::State::default(),
            rawinput: crate::win32::rawinput::State::default(),
            seh: seh64::State::default(),
            ttfont: ttfont::State::default(),
            edit_fonts: Default::default(),
            gdipath: gdipath::State::default(),
            vmem: vmem::State::default(),
            env: env::State::default(),
            fpu_result: None,
            global_atoms: Vec::new(),
            file_paths: HashMap::new(),
            file_access: HashMap::new(),
            kept_times: HashMap::new(),
            resource_sizes: HashMap::new(),
            data_files: Default::default(),
            module_refs: Default::default(),
            unloaded: Default::default(),
            dll_notices: Default::default(),
            finds: HashMap::new(),
            imalloc: 0,
            uia_reserved: [0; 2],
            rot: 0,
            clipboard: crate::win32::clipboard::Clipboard::default(),
            clipboard_object: 0,
            cxx32: Default::default(),
            dynamic_imports: Vec::new(),
            dynamic_resolved: Vec::new(),
            dynamic_index: HashMap::new(),
            sysaddr: Default::default(),
            wide_strings: HashMap::new(),
            unhandled_filter: 0,
            error_mode: 0,
            start: Default::default(),
            current_dir: b"C:\\".to_vec(),
            process_parameters: procparams::State::default(),
            shell_folders: HashMap::new(),
            shell_enumerations: HashMap::new(),
            desktop_folder: 0,
            jobs: jobs::JobState::default(),
            sync: sync::SyncState::default(),
            launcher: LauncherSlot::default(),
            pid: test_process.unwrap_or_else(crate::win32::tid::first_program),
            #[cfg(any(test, feature = "testing"))]
            test_process: test_process.unwrap_or(0),
            helper: false,
            std_handles: [0; 3],
            std_handles_duplicated: false,
            std_given: false,
            startup_show: None,
            startup_link: None,
            startup_link_va: [0; 2],
            startup_crt_block: None,
            startup_crt_block_va: 0,
            std_none: [false; 3],
            crt_no_std: [false; 3],
            console_std_closed: [false; 3],
            std_not_inherited: [false; 3],
            pending_token: None,
            current_thread: 1,
            fs_redirection_off: Default::default(),
            utf8_paths: Vec::new(),
            file_apis_oem: false,
            command_line: String::new(),
            main_thread: 1,
            stubbed: Default::default(),
            code_thunks: Default::default(),
            wide_data: Default::default(),
            waits: Default::default(),
            waits_stopping: Default::default(),
            timer_queues: Default::default(),
            callback_stacks: Default::default(),
            ipc: ipc::State::default(),
            sandbox: sandbox::Local::default(),
            procs: procs::Local::default(),
            restart_requested: false,
            system_image_lists: [0; 2],
            class_objects: Vec::new(),
            com_state: HashMap::new(),
            dpi_contexts: HashMap::new(),
            program_path: Vec::new(),
            app_user_model_id: None,
            file_mappings: HashMap::new(),
            file_mapping_protect: HashMap::new(),
            image_mappings: Default::default(),
            mapped_views: HashMap::new(),
            mapped_files: Default::default(),
            section_bytes: HashMap::new(),
            section_copies: HashMap::new(),
            token: security::store::default_token(),
        }
    }
}

impl SharedState {
    /// A handle for a new window, unique across the processes running: the
    /// process's slot in the high bits (see `kobj::window_process`).
    pub fn new_hwnd(&mut self) -> u32 {
        let pid = self.pid;
        let high = *self.gui.hwnd_high.get_or_insert_with(|| crate::win32::kobj::window_slot(pid) << crate::win32::kobj::HWND_SLOT_SHIFT);
        let low = self.gui.next_hwnd;
        self.gui.next_hwnd = if low + 2 >= 1 << crate::win32::kobj::HWND_SLOT_SHIFT { 0x1000 } else { low + 2 };
        let hwnd = high | low;
        crate::win32::kobj::with(|k| k.add_window(hwnd, pid));
        hwnd
    }

    /// Whether this kernel runs on ARM64 (the aarch64 kernel; hosted OTW
    /// takes the machine from the program, [`SharedState::native_arm64`]).
    pub const KERNEL_ARM64: bool = matches!(crate::win32::spawn::THIS_CPU, Some(crate::win32::spawn::Cpu::Arm64));

    /// The machine's own PE machine value, as IsWow64Process2 answers it
    /// for its native machine: ARM64 (`0xAA64`) or x64 (`0x8664`).
    pub fn native_machine(&self) -> u16 {
        if self.native_arm64 || self.arm64 {
            crate::kernel::pe::IMAGE_FILE_MACHINE_ARM64
        } else {
            crate::kernel::pe::IMAGE_FILE_MACHINE_AMD64
        }
    }

    /// A 32-bit x86 program on an ARM64 machine (#1339): what Windows on
    /// ARM's emulation tells one.
    pub fn x86_on_arm64(&self) -> bool {
        !self.x64 && self.native_machine() == crate::kernel::pe::IMAGE_FILE_MACHINE_ARM64
    }

    /// Clear all per-process state before another desktop shortcut starts.
    /// The `Rc` itself is preserved so the host GUI keeps observing it.
    pub fn reset_for_process(&mut self) {
        self.gui = GuiState::default();
        self.arm64 = false;
        self.native_arm64 = Self::KERNEL_ARM64;
        self.heap_next = HEAP_BASE;
        self.next_handle = 0x200;
        self.kernel_handles = handle_values::KernelHandles::default();
        self.pinned.clear();
        self.stand_ins.clear();
        self.registered_messages = 0xC000;
        self.last_error = 0;
        // The leaves' state that goes with the program (WinSock's).
        dlls::registry::reset_for_process(self);
        self.ext.reset::<netcfg::watch::Watch>();
        self.tls_slots = vec![None; 64];
        self.crt = CrtGlobals::default();
        self.heap.reset();
        self.gdi = crate::win32::gdi::GdiState::default();
        self.files.clear();
        self.started = std::time::Instant::now();
        self.crt_tables = crate::win32::crt::CrtTables::default();
        self.fpu_result = None;
        self.global_atoms.clear();
        self.file_paths.clear();
        self.resource_sizes.clear();
        self.data_files = Default::default();
        self.module_refs = Default::default();
        self.unloaded = Default::default();
        self.dll_notices = Default::default();
        crate::win32::shares::with(|s| s.let_go_all(self.pid));
        self.finds.clear();
        self.imalloc = 0;
        self.rot = 0;
        // Clipboard data outlives the process; its handles do not.
        self.clipboard.reset_process();
        self.clipboard_object = 0;
        self.cxx32.clear();
        self.dynamic_imports.clear();
        self.dynamic_resolved.clear();
        self.dynamic_index.clear();
        self.sysaddr = Default::default();
        self.sync = sync::SyncState::default();
    }

    /// Milliseconds since the machine started (GetTickCount): one clock for
    /// every process, as on Windows (see `clock::boot`).
    pub fn ticks(&self) -> u64 {
        crate::win32::clock::uptime_ms()
    }

    /// Standard handle `index` as a value to give a child (#1224): NULL
    /// for none, its pipe or file, else the standard value (-10, -11, -12)
    /// that stands for the console's.
    pub fn std_value(&self, index: usize) -> u32 {
        match self.std_handles[index] {
            0 if self.std_none[index] => 0,
            0 => (-10 - index as i32) as u32,
            handle => handle,
        }
    }

    /// A stand-in handle for `kind` (#1383): a handle number with no
    /// object behind it in OTW's tables, noted as handed out (see
    /// `stand_ins`). A multiple of 4, as every kernel handle is; None when
    /// every value is in use (`alloc_kernel_handle`).
    pub fn stand_in(&mut self, kind: &'static str) -> Option<u32> {
        let handle = self.alloc_kernel_handle()?;
        self.stand_ins.insert(handle, kind);
        Some(handle)
    }

    /// A stand-in whose object lives in a leaf's own table (a socket in
    /// WinSock's, which CloseHandle does not reach): its value is not
    /// handed out again until the leaf takes it out of `pinned` (#1466).
    pub fn pinned_stand_in(&mut self, kind: &'static str) -> Option<u32> {
        let handle = self.stand_in(kind)?;
        self.pinned.insert(handle);
        Some(handle)
    }

    /// A number, one by one, for what is no kernel handle: a cookie, a
    /// heap's, a provider's, a hook's. A kernel handle (one CloseHandle
    /// closes: a file, a mapping, a snapshot, a find, a socket...) is
    /// [`Self::alloc_kernel_handle`]'s, a multiple of 4 (#1451): the low
    /// two bits are the program's (`no_handle::untag`), so a handle closed
    /// is never read as a neighbour still open. These numbers are never
    /// multiples of 4, so none is ever a kernel handle's value (#1466:
    /// they have a counter of their own). One with no table of its own is
    /// a [`Self::stand_in`]; a USER object's is [`Self::alloc_user_handle`].
    pub fn alloc_handle(&mut self) -> u32 {
        loop {
            self.next_handle = self.next_handle.wrapping_add(1);
            if self.next_handle < 0x200 {
                self.next_handle = 0x201;
            }
            if self.next_handle & 3 != 0 {
                return self.next_handle;
            }
        }
    }

    /// A USER object's number (an icon's, a cursor's, an accelerator
    /// table's): one range for all of them, each number once (#1466: an
    /// [`Self::alloc_handle`] number or'ed into a range per kind gave an
    /// icon made after a million numbers an early icon's value, and a menu's
    /// an icon's).
    pub fn alloc_user_handle(&mut self) -> u32 {
        USER_HANDLES.wrapping_add(self.alloc_handle())
    }

    /// Allocate guest heap memory. The name is historical: allocations are
    /// now freeable through [`GuestHeap::free`].
    pub fn bump_alloc(&mut self, size: u32) -> u32 {
        self.heap.alloc(size).unwrap_or(0)
    }
}
