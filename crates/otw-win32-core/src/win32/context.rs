//! A loaded module's exports and the context an API call runs in: what it resolves to and the system calls of the kernel.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Export facts for a genuine PE module mapped into guest memory.
#[derive(Clone, Debug, Default)]
pub struct LoadedModule {
    pub name: String,
    pub image_base: u32,
    pub size: u32,
    pub exports_by_name: HashMap<String, u32>,
    pub exports_by_ordinal: HashMap<u16, u32>,
    /// Exports that forward to another DLL (`DLL.Name` or `DLL.#ordinal`).
    pub forwards_by_name: HashMap<String, String>,
    pub forwards_by_ordinal: HashMap<u16, String>,
    /// Where it was loaded from (`C:\\...`), for modules loaded at run time.
    pub path: Vec<u8>,
    /// Its entry point (DllMain), if any.
    pub entry: u32,
    /// Its TLS callbacks, and the TLS index of its `__declspec(thread)`
    /// data for a DLL loaded at run time.
    pub tls_callbacks: Vec<u32>,
    pub tls_index: Option<u32>,
    /// It has such data, or TLS callbacks (a TLS directory).
    pub thread_local: bool,
    /// Its place, from 1, in the order the process's DLLs were told
    /// DLL_PROCESS_ATTACH (0: it is being told). None: it is told nothing
    /// (`dll_notices`, #2620).
    pub attached: Option<u32>,
    /// Being unloaded, or unloaded with its memory still there (`unload`):
    /// not one of the process's modules any more, only what lies there.
    pub going: bool,
    /// A side-by-side assembly's file (`sxs`): only its path, or its name
    /// where that assembly's context is active, means it.
    pub private: bool,
}

impl LoadedModule {
    /// Whether `address` is in its image.
    pub fn contains(&self, address: u32) -> bool {
        address >= self.image_base && address - self.image_base < self.size
    }

    pub fn from_image(name: String, image: &PeImage) -> Self {
        Self::at(name, image, image.image_base)
    }

    /// A DLL loaded with the program.
    pub fn at_start(module: &crate::kernel::loader::MappedModule) -> Self {
        let callbacks = crate::kernel::loader::tls_callbacks(module);
        // (Where it is mapped below 4 GiB, as its exports are, and its
        // entry point.)
        let low = |callback: u64| match module.image.high_base() {
            Some(high) => (callback - high) as u32 + module.image.image_base,
            None => callback as u32,
        };
        Self {
            thread_local: callbacks.is_some(),
            tls_callbacks: callbacks.unwrap_or_default().into_iter().map(low).collect(),
            ..Self::from_image(module.name.clone(), &module.image)
        }
    }

    /// A module mapped at `base` (its preferred base unless relocated).
    pub fn at(name: String, image: &PeImage, base: u32) -> Self {
        let mut module = Self {
            name,
            image_base: base,
            size: image.size_of_image,
            entry: if image.entry_rva == 0 { 0 } else { base.wrapping_add(image.entry_rva) },
            ..Self::default()
        };
        let Some(exports) = &image.export_directory else {
            return module;
        };
        let ordinal_of = |index: usize| {
            exports
                .ordinal_base
                .checked_add(index as u32)
                .and_then(|value| u16::try_from(value).ok())
        };
        for (index, rva) in exports.addresses.iter().enumerate() {
            if *rva == 0 {
                continue;
            }
            let Some(ordinal) = ordinal_of(index) else {
                continue;
            };
            match exports.forwarders.get(&index) {
                Some(target) => {
                    module.forwards_by_ordinal.insert(ordinal, target.clone());
                }
                None => {
                    module.exports_by_ordinal.insert(ordinal, base.wrapping_add(*rva));
                }
            }
        }
        for (name, index) in &exports.names {
            let Some(rva) = exports.addresses.get(*index).filter(|rva| **rva != 0) else {
                continue;
            };
            match exports.forwarders.get(index) {
                Some(target) => {
                    module.forwards_by_name.insert(name.clone(), target.clone());
                }
                None => {
                    module.exports_by_name.insert(name.clone(), base.wrapping_add(*rva));
                }
            }
        }
        module
    }
}

/// Context shared by API handlers.
#[derive(Clone, Debug)]
pub struct ApiContext {
    pub image_base: u32,
    pub command_line_va: u32,
    /// Genuine modules available to `LoadLibraryA`/`GetProcAddress`: those
    /// mapped at start, then those loaded at run time.
    pub modules: Rc<RefCell<Vec<LoadedModule>>>,
    pub shared: Rc<RefCell<SharedState>>,
    /// Guest-callable addresses of Rust-backed USER32 window procedures,
    /// keyed by address (for direct dispatch) and by name.
    pub procs: Rc<HashMap<u32, String>>,
    pub builtin: Rc<HashMap<String, u32>>,
}

impl Default for ApiContext {
    fn default() -> Self {
        Self {
            image_base: 0,
            command_line_va: 0,
            modules: Rc::new(RefCell::new(Vec::new())),
            shared: Rc::new(RefCell::new(SharedState::default())),
            procs: Rc::new(HashMap::new()),
            builtin: Rc::new(HashMap::new()),
        }
    }
}

impl ApiContext {
    /// Address of a built-in window procedure such as `DefWindowProcA`.
    pub fn builtin_proc(&self, name: &str) -> u32 {
        self.builtin.get(name).copied().unwrap_or(0)
    }

    /// The Win32 side of a new process whose image the kernel loaded with
    /// [`entry_points`].
    pub fn for_image(image: &Image, shared: Rc<RefCell<SharedState>>) -> Self {
        let procs: HashMap<u32, String> = image
            .iat
            .entries
            .iter()
            .filter(|entry| entry.dll.eq_ignore_ascii_case("user32.dll"))
            .filter_map(|entry| {
                let name = entry.name.as_str()?;
                (name.starts_with("Def") || name.starts_with("OTW_"))
                    .then(|| (entry.thunk_va, name.to_owned()))
            })
            .collect();
        let mut builtin = HashMap::new();
        for (dll, name) in entry_points() {
            if dll != DYNAMIC_DLL {
                builtin.insert(name.clone(), image.entry_point(&dll, &name).unwrap_or(0));
            }
        }
        for module in &image.modules {
            let start = module.image.image_base & !0xFFF;
            let end = (module.image.image_base + module.memory.len() as u32 + 0xFFF) & !0xFFF;
            shared.borrow_mut().heap.reserve(start, end);
        }
        shared.borrow_mut().x64 = image.main().is64;
        shared.borrow_mut().command_line = image.command_line.clone();
        shared.borrow_mut().arm64 = image.main().is_arm64();
        shared.borrow_mut().native_arm64 = crate::win32::SharedState::KERNEL_ARM64 || image.main().is_arm64();
        shared.borrow_mut().large_address_aware = !image.main().is64 && image.main().large_address_aware();
        shared.borrow_mut().stack = image.main().stack_header();
        // (Or a DLL it brings calls the native API: msys-2.0.dll, #1894.)
        shared.borrow_mut().needs_nt = !image.main().is64
            && (unicode::needs_nt(image.main()) || image.modules.iter().any(|module| unicode::imports_native_calls(&module.image)));
        shared.borrow_mut().supported_os = image.main().supported_os().into_iter().max();
        let manifest = crate::kernel::resources::manifest(image.main());
        shared.borrow_mut().uxtheme.themed = manifest.as_deref().is_some_and(theme::manifest_uses_common_controls_6);
        // Its DPI awareness, as its manifest says (#23).
        *shared.borrow_mut().gui.ext.get_mut::<crate::win32::dpi::ProcessDpi>() = crate::win32::dpi::ProcessDpi::from_manifest(manifest.as_deref());
        // (Its stock fonts at its DPI, #1773.)
        crate::win32::nt::stock_fonts_at_process_dpi(&mut shared.borrow_mut());
        // (Its screen: logical when it is unaware and the scale is above
        // 100 %, #1771.)
        crate::win32::virtualized::refresh(&mut shared.borrow_mut().gui);
        {
            // UAC virtualization: an old 32-bit program, unelevated, that
            // does not say what it needs (no requestedExecutionLevel).
            let mut state = shared.borrow_mut();
            let token = &mut state.token;
            token.virtualized = !image.main().is64 && !token.elevated && !token.is_legacy() && !image.main().requests_execution_level();
        }
        if image.main().is64 {
            shared.borrow_mut().heap.add_range(crate::kernel::memory::HEAP64_EXTRA_BASE, crate::kernel::memory::HEAP64_EXTRA_SIZE);
        }
        // The import slots of functions (a variable's holds its address):
        // `sysaddr::bind_imports` gives each its function's one address.
        shared.borrow_mut().sysaddr.imports = image
            .iat
            .entries
            .iter()
            .filter(|entry| entry.slot_va != 0 && image.read_u32(entry.slot_va) == Some(entry.thunk_va))
            .cloned()
            .collect();
        // MSVCRT's program path variables, for its start-up to fill in
        // once the path is known (`msvcrt64`).
        for entry in image.iat.entries.iter().filter(|e| e.slot_va != 0 && crt_base::is_msvcrt(&e.dll)) {
            if let Some(name @ ("_pgmptr" | "_wpgmptr" | "_environ" | "_wenviron")) = entry.name.as_str() {
                if let Some(variable) = image.read_u32(entry.slot_va) {
                    builtin.insert(format!("__variable_{name}"), variable);
                }
            }
            // And the blocks its first call fills in (#2328).
            if let Some(name) = entry.name.as_str().filter(|n| dlls::registry::crt().msvcrt_fills_at_first_call(n)) {
                if let Some(variable) = image.read_u32(entry.slot_va) {
                    builtin.insert(format!("__variable_{name}"), variable);
                    builtin.insert(crt_base::IMPORTED_BLOCKS.to_owned(), 1);
                }
            }
        }
        builtin.insert(
            "__dynamic_base".to_owned(),
            image.entry_point(DYNAMIC_DLL, "slot0").unwrap_or(0),
        );
        let ctx = Self {
            image_base: image.main().image_base,
            command_line_va: image.command_line_va,
            modules: Rc::new(RefCell::new(
                image
                    .modules
                    .iter()
                    .map(LoadedModule::at_start)
                    .collect(),
            )),
            shared,
            procs: Rc::new(procs),
            builtin: Rc::new(builtin),
        };
        modrefs::note_startup_imports(&ctx, &image.iat.entries);
        ctx
    }

    /// Whether a call is a system service: a `syscall` of NTDLL's stubs
    /// (`nt::service_thunk`).
    /// Whether a call came through the thunk of a system service
    /// (`nt::SERVICE_DLL`).
    fn is_service(&self, dll: &str, name: &ImportName) -> bool {
        if dll != DYNAMIC_DLL {
            return false;
        }
        let Some(slot) = name.as_str().and_then(|n| n.strip_prefix("slot")).and_then(|n| n.parse::<usize>().ok()) else {
            return false;
        };
        self.shared.borrow().dynamic_imports.get(slot).is_some_and(|(dll, _)| dll == nt::SERVICE_DLL)
    }

    /// The function behind a call: `GetProcAddress` results for Rust-backed
    /// DLLs are handed out as numbered dynamic thunks. Nothing is copied
    /// (#394: the slot's DLL and function name were, twice per call: for
    /// its argument count, then for the call).
    fn resolve<'a>(&self, dll: &'a str, name: &'a ImportName) -> Option<Resolved<'a>> {
        self.resolve_routed(dll, name, &route::Route::default())
    }

    /// [`ApiContext::resolve`] for an import's call: a function its
    /// earlier calls found to be the DLL's own is not looked up among
    /// the others' again (`route`, #2888).
    fn resolve_routed<'a>(&self, dll: &'a str, name: &'a ImportName, route: &route::Route) -> Option<Resolved<'a>> {
        if dll != DYNAMIC_DLL {
            // A function Windows exports from this DLL too is the DLL's
            // that OTW has it in (`also_exported`, #2486).
            let also = name.as_str().filter(|_| route::open(route, route::Stage::AlsoExported, dll, name));
            let dll = also.and_then(|text| crate::win32::also_exported::owner(dll, text)).unwrap_or(dll);
            return Some(Resolved::Direct(dll, name));
        }
        let slot = name.as_str()?.strip_prefix("slot")?.parse::<usize>().ok()?;
        self.shared.borrow().dynamic_resolved.get(slot).cloned().map(Resolved::Dynamic)
    }
}

/// A call's DLL and function after `ApiContext::resolve`.
pub(super) enum Resolved<'a> {
    /// As the call named them.
    Direct(&'a str, &'a ImportName),
    /// A dynamic thunk's (`GetProcAddress`).
    Dynamic(std::rc::Rc<(String, ImportName)>),
}

impl Resolved<'_> {
    fn dll(&self) -> &str {
        match self {
            Resolved::Direct(dll, _) => dll,
            Resolved::Dynamic(target) => &target.0,
        }
    }

    fn name(&self) -> &ImportName {
        match self {
            Resolved::Direct(_, name) => name,
            Resolved::Dynamic(target) => &target.1,
        }
    }
}

/// A dynamic thunk's target as `ApiContext::resolve` hands it out: a
/// system service is NTDLL's function (see `is_service`), `#n` an
/// ordinal.
pub(crate) fn dynamic_target(dll: &str, name: &str) -> std::rc::Rc<(String, ImportName)> {
    let dll = if dll == nt::SERVICE_DLL { "ntdll.dll".to_string() } else { dll.to_string() };
    let import = match name.strip_prefix('#').and_then(|n| n.parse::<u16>().ok()) {
        Some(ordinal) => ImportName::Ordinal(ordinal),
        None => ImportName::ByName(name.to_string()),
    };
    std::rc::Rc::new((dll, import))
}

/// Pseudo-DLL of the thunks handed out by `GetProcAddress`.
pub(super) const DYNAMIC_DLL: &str = "OTW_DYNAMIC";

pub fn entry_points() -> Vec<(String, String)> {
    let mut entries: Vec<(String, String)> = BUILTIN_PROCS
        .iter()
        .map(|name| ("USER32.dll".to_owned(), (*name).to_owned()))
        .collect();
    entries.extend(
        BUILTIN_COM
            .iter()
            .chain(shellfolder::METHODS)
            .chain(dragdrop::DATA_METHODS)
            .chain(dragdrop::HELPER_METHODS)
            .map(|name| ("OLE32.dll".to_owned(), (*name).to_owned())),
    );
    // The leaves' COM methods (DirectWrite's, Direct3D 11's, sound's, the
    // shell's, OLE's objects', the Windows Runtime's, the Task
    // Scheduler's).
    dlls::registry::entry_points(&mut entries);
    entries.extend(nt6::objctx::methods().map(|name| ("OLE32.dll".to_owned(), (*name).to_owned())));
    entries.extend(nt6::marshal::methods().map(|name| ("OLE32.dll".to_owned(), (*name).to_owned())));
    // Proxies' methods, the channel window's procedure, the global
    // interface table's methods (#1622).
    entries.extend(nt6::proxy::entry_names().map(|name| ("OLE32.dll".to_owned(), name)));
    entries.push(("OLE32.dll".to_owned(), nt6::apartment::CHANNEL_PROC.to_owned()));
    entries.push(("OLE32.dll".to_owned(), nt6::apartment::MTA_WORKER.to_owned()));
    entries.extend(nt6::git::METHODS.iter().chain(nt6::agile::METHODS).map(|name| ("OLE32.dll".to_owned(), (*name).to_owned())));
    // The Windows Runtime's error objects' methods (#2683).
    entries.extend(nt6::rterror::methods().map(|name| ("OLE32.dll".to_owned(), name.to_owned())));
    // The class objects' methods (#2488).
    entries.extend(nt6::classobj::METHODS.iter().map(|name| ("OLE32.dll".to_owned(), (*name).to_owned())));
    // The system monikers' methods (#1623).
    entries.extend(nt6::moniker::METHODS.iter().chain(nt6::moniker::ENUM_METHODS).map(|name| ("OLE32.dll".to_owned(), (*name).to_owned())));
    entries.extend(nt6::olereg::VERB_METHODS.iter().chain(nt6::olereg::FORMAT_METHODS).map(|name| ("OLE32.dll".to_owned(), (*name).to_owned())));
    entries.extend(nt6::typelib::METHODS.iter().map(|name| ("OLE32.dll".to_owned(), (*name).to_owned())));
    entries.extend(nt6::typeinfo::METHODS.iter().chain(nt6::typeinfo::STD_DISPATCH_METHODS).chain(nt6::typecomp::METHODS).map(|name| ("OLE32.dll".to_owned(), (*name).to_owned())));
    entries.extend(xp_user::UIA_RESERVED_METHODS.iter().map(|name| ("UIAutomationCore.dll".to_owned(), (*name).to_owned())));
    entries.push(("KERNEL32.dll".to_owned(), "OTW_ThreadStart".to_owned()));
    entries.push(("KERNEL32.dll".to_owned(), "OTW_ServiceMainStart".to_owned()));
    entries.push(("KERNEL32.dll".to_owned(), "OTW_WaveCallbacks".to_owned()));
    entries.push(("KERNEL32.dll".to_owned(), "OTW_IpChangeCallbacks".to_owned()));
    entries.push(("KERNEL32.dll".to_owned(), netcfg::watch::THREAD.to_owned()));
    entries.push(("KERNEL32.dll".to_owned(), "OTW_CtrlRoutine".to_owned()));
    entries.push(("KERNEL32.dll".to_owned(), workers::TIMER_THREAD.to_owned()));
    entries.push(("KERNEL32.dll".to_owned(), workers::POOL_CALL.to_owned()));
    entries.push(("KERNEL32.dll".to_owned(), workers::WAIT_THREAD.to_owned()));
    entries.push(("KERNEL32.dll".to_owned(), workers::POOL_WORKER.to_owned()));
    entries.push(("KERNEL32.dll".to_owned(), apc::APC_RETURN.to_owned()));
    // The Windows Runtime's metadata builder (RoGetParameterizedTypeInstanceIID).
    entries.extend(nt6::roiid::entry_names().into_iter().map(|name| ("KERNEL32.dll".to_owned(), name)));
    entries.extend(
        (0..kernel32::DYNAMIC_SLOTS).map(|slot| (DYNAMIC_DLL.to_owned(), format!("slot{slot}"))),
    );
    entries
}

/// A 32-bit thread's own last error, made the process's for a call while
/// other threads of the process run on CPUs of their own (#395): its
/// thread, to keep what the call leaves when it ends. Taking turns, the
/// threads keep theirs as they come off the CPU (`sync::run_ready_threads`);
/// a 64-bit thread keeps it in its TEB. With one last error for every
/// thread at once, a thread's ReadFile left ERROR_IO_PENDING and another's
/// call cleared it before the first asked GetLastError: 32-bit Firefox
/// read 0, took its IPC pipe for broken and closed it.
fn own_last_error(ctx: &ApiContext, memory: &dyn GuestMemory, x64: bool) -> Option<u32> {
    if x64 || !(memory.is_worker() || memory.others_running()) {
        return None;
    }
    let thread = memory.current_thread();
    let mut shared = ctx.shared.borrow_mut();
    shared.last_error = shared.sync.last_error_of(thread);
    Some(thread)
}

/// Where a 32-bit thread of a program for Windows NT has its last error:
/// in its TEB, as a 64-bit thread (`native::TEB_LAST_ERROR`), where code
/// with GetLastError and SetLastError inline (`fs:[0x34]`) reads and
/// writes it without a call. Kept only aside, such code read back what it
/// had set itself after a call that failed, and a call that succeeds left
/// another error than the program's (#2494). A Windows 95 program's
/// thread block has other things there.
fn teb32_last_error(ctx: &ApiContext, memory: &dyn GuestMemory, x64: bool) -> Option<u32> {
    let nt = !x64 && ctx.shared.borrow().needs_nt;
    nt.then(|| memory.current_tib() + crate::kernel::layout::TIB32_LAST_ERROR as u32)
}

/// The subsystem's entry point (`SystemCalls::call`), before what is done
/// on the way out of a call.
impl ApiContext {
    /// Close this process's handles another process closed as it
    /// duplicated them out (`kobj::exported`, #1429), as the program's own
    /// CloseHandle would (a file's mapping for good, as a push with
    /// DUPLICATE_CLOSE_SOURCE closes it, #1400); the thread's last error is
    /// left as it was.
    fn close_revoked(&self, memory: &mut dyn GuestMemory, x64: bool) {
        let pid = self.shared.borrow().pid;
        let revoked = crate::win32::kobj::exported::take_revoked(pid);
        if revoked.is_empty() {
            return;
        }
        let error = self.shared.borrow().last_error;
        let teb_error = x64.then(|| memory.read_u32(memory.current_tib() + native::TEB_LAST_ERROR)).flatten();
        let close = ImportName::ByName("CloseHandle".into());
        for handle in revoked {
            if self.shared.borrow().file_mappings.contains_key(&handle) {
                crate::win32::xp::forget_mapping(self, memory, handle);
                continue;
            }
            let args = crate::kernel::syscall::Args::from_wide(&[u64::from(handle)], x64);
            let _ = self.call_subsystem(memory, "KERNEL32.dll", &close, &args, 0);
        }
        self.shared.borrow_mut().last_error = error;
        if let Some(teb_error) = teb_error {
            let _ = memory.write_u32(memory.current_tib() + native::TEB_LAST_ERROR, teb_error);
        }
    }

    /// The calling thread's last error is `error`: in its TEB too, save a
    /// Windows 95 program's (`teb32_last_error`).
    pub fn set_thread_error(&self, memory: &mut dyn GuestMemory, x64: bool, error: u32) {
        self.shared.borrow_mut().last_error = error;
        if let Some(at) = teb32_last_error(self, memory, x64) {
            let _ = memory.write_u32(at, error);
        }
        if x64 {
            let _ = memory.write_u32(memory.current_tib() + native::TEB_LAST_ERROR, error);
        }
    }

    /// The calling thread's last error.
    fn thread_error(&self, memory: &mut dyn GuestMemory, x64: bool) -> u32 {
        let own = x64.then(|| memory.read_u32(memory.current_tib() + native::TEB_LAST_ERROR)).flatten();
        own.unwrap_or_else(|| self.shared.borrow().last_error)
    }

    fn call_subsystem(
        &self,
        memory: &mut dyn GuestMemory,
        dll: &str,
        name: &ImportName,
        args: &crate::kernel::syscall::Args,
        caller: u32,
    ) -> Option<ApiOutcome> {
        use route::Stage;
        let (dll_in, name_in) = (dll, name);
        // What the import's earlier calls heard from the parts asked by
        // the DLL and the name alone (#2888): those that said no are not
        // asked again. The others are asked on every call, as before.
        let route = args.route();
        let resolved = self.resolve_routed(dll, name, route)?;
        let (dll, name) = (resolved.dll(), resolved.name());
        // OLEAUT32's functions OTW has by name, imported by ordinal (#681).
        let name = ole::import_of_width(dll, name, !args.x64());
        let may = |stage: Stage| route::open(route, stage, dll, name);
        // Its first call into USER or GDI makes the thread a GUI thread (#879).
        user::made_call(self, memory.current_thread(), dll, name);
        // A file call's disk work may run without the process's lock (`slow`).
        let _file_call = name.as_str().filter(|_| may(Stage::FileCalls)).and_then(slow::file_call);
        // Now and then the process tells the others about itself (`procs`).
        procs::tick(self, memory);
        // What its sound has done since (buffers played, events due): the
        // leaves' polls.
        dlls::registry::poll(self, memory);
        // Completion routines of I/O that ended meanwhile, queued (#1530).
        crate::win32::io_routines::look(self, memory);
        // Folder watches' events the file layer could not set at once
        // (#1831).
        crate::win32::dirwatch::drain();
        crate::win32::registry::notify::drain();
        self.shared.borrow_mut().current_thread = memory.current_thread();
        // What other processes asked of this one's memory.
        remote::serve(self, memory);
        // Its own handles another process closed as it duplicated them
        // out of this one (DUPLICATE_CLOSE_SOURCE, #1429): closed now,
        // before the call looks at its handles.
        self.close_revoked(memory, args.x64());
        // Its values of `kobj`'s handed out again: closed no more (#1479).
        crate::win32::handle_values::forget_reissued(self);
        // A DLL's COM entry points and the class objects (#2488).
        if let Some(answer) = name.as_str().filter(|_| may(Stage::ClassObjects)).and_then(|text| nt6::classobj::call(self, memory, dll, text, args.all_wide())) {
            return answer;
        }
        // A system service (a `syscall` of a 64-bit NTDLL's stubs, a
        // 32-bit one's `call edx` through its service table): marked while
        // it runs, so that what it does is not handed to a sandbox's
        // interception again (#360: a 32-bit process's denied CreateFile
        // went back into the interception it came from, 48 levels deep).
        let _service = self.is_service(dll_in, name_in).then(|| ServiceMark::enter(self));
        // A standard value (-10, -11, -12) names the standard handle
        // (#1231).
        let standard_args;
        let args = match name.as_str().and_then(|text| crate::win32::no_handle::standard(self, memory, text, args)) {
            Some(crate::win32::no_handle::Standard::Done(value, count)) => return Some(ApiOutcome::wide(value, count)),
            Some(crate::win32::no_handle::Standard::Args(translated)) => {
                standard_args = translated.routed(route.clone());
                &standard_args
            }
            None => args,
        };
        // A handle with its low two bits set is the handle (#1383).
        let untagged_args;
        let args = match name.as_str().and_then(|text| crate::win32::no_handle::untagged(self, text, args)) {
            Some(untagged) => {
                untagged_args = untagged.routed(route.clone());
                &untagged_args
            }
            None => args,
        };
        // What another process gave this one, taken in (#1400).
        if let Some(text) = name.as_str() {
            crate::win32::no_handle::adopt_given(self, text, args.all_wide());
        }
        // A value that is no handle, or no file (#1223).
        if let Some((error, count)) = name.as_str().and_then(|text| crate::win32::no_handle::refused(self, text, args.all_wide())) {
            self.shared.borrow_mut().last_error = error;
            // (Nothing read or written, `pipe2495.c err`, #2495.)
            if name.as_str().is_some_and(|text| matches!(text, "ReadFile" | "WriteFile")) && args.wide(3) != 0 {
                let _ = memory.write_u32_at(args.wide(3), 0);
            }
            if args.x64() {
                let _ = memory.write_u32(memory.current_tib() + native::TEB_LAST_ERROR, error);
            }
            return Some(ApiOutcome::new(0, count));
        }
        // A window station's or a desktop's handle given to a handle
        // function (#2338).
        if let Some(text) = name.as_str().filter(|_| may(Stage::DesktopHandles)) {
            if args.x64() {
                let own = memory.read_u32(memory.current_tib() + native::TEB_LAST_ERROR).unwrap_or(0);
                self.shared.borrow_mut().last_error = own;
            }
            if let Some(outcome) = sandbox::desktop_handles::call(self, memory, text, args.all_wide()) {
                if args.x64() {
                    let error = self.shared.borrow().last_error;
                    let _ = memory.write_u32(memory.current_tib() + native::TEB_LAST_ERROR, error);
                }
                return Some(outcome);
            }
        }
        // A process or thread handle without the right the call needs
        // (#1364).
        if let Some((value, count)) = name.as_str().and_then(|text| sync::access::refused_call(self, text, args.all_wide())) {
            // (An NTDLL call returns the status and sets no last error.)
            if !name.as_str().is_some_and(|text| text.starts_with("Nt")) {
                self.shared.borrow_mut().last_error = 5; // ERROR_ACCESS_DENIED
                if args.x64() {
                    let _ = memory.write_u32(memory.current_tib() + native::TEB_LAST_ERROR, 5);
                }
            }
            return Some(ApiOutcome::new(value, count));
        }
        // An event's or a timer's handle without the right the call needs
        // (#2332).
        if let Some(refused) = name.as_str().and_then(|text| crate::win32::objaccess::refused(self, text, args.all_wide())) {
            if let Some(error) = refused.error {
                self.set_thread_error(memory, args.x64(), error);
            }
            return Some(ApiOutcome::new(refused.value, refused.args));
        }
        // A leaf's stand-in used as a file (a socket's ReadFile, WriteFile,
        // GetFileType, CloseHandle, DuplicateHandle, #1529), its last error
        // in the TEB of a 64-bit thread.
        if let Some(text) = name.as_str().filter(|text| dlls::registry::is_stand_in_call(self, text, args.all_wide())) {
            if args.x64() {
                let own = memory.read_u32(memory.current_tib() + native::TEB_LAST_ERROR).unwrap_or(0);
                self.shared.borrow_mut().last_error = own;
            }
            if let Some(outcome) = dlls::registry::handle_call(self, memory, text, args.all_wide()) {
                if args.x64() {
                    let error = self.shared.borrow().last_error;
                    let _ = memory.write_u32(memory.current_tib() + native::TEB_LAST_ERROR, error);
                }
                return Some(outcome);
            }
        }
        // A stand-in closed is no handle from now on (#1383).
        if matches!(name.as_str(), Some("CloseHandle" | "NtClose")) {
            if let Some(handle) = u32::try_from(args.wide(0)).ok() {
                self.shared.borrow_mut().stand_ins.remove(&handle);
            }
        }
        // A path function of "" or NULL fails before anything is looked
        // up, in both widths (#1915).
        if let Some(text) = name.as_str() {
            if let Some(outcome) = empty_path::call(self, memory, text, args.wide(0)) {
                if args.x64() {
                    let error = self.shared.borrow().last_error;
                    let _ = memory.write_u32(memory.current_tib() + native::TEB_LAST_ERROR, error);
                }
                return Some(outcome);
            }
        }
        // The module calls of a file loaded as a data file (#2420) and
        // the resource lookups and enumerations (#2450), the last error
        // a 64-bit thread's own.
        if let Some(text) = name.as_str().filter(|_| may(Stage::DataFiles)) {
            let teb = memory.current_tib() + native::TEB_LAST_ERROR;
            if args.x64() {
                let own = memory.read_u32(teb).unwrap_or(0);
                self.shared.borrow_mut().last_error = own;
            }
            let answer = match crate::win32::datafile::call(self, memory, text, args.all_wide()) {
                None => crate::win32::resenum::call(self, memory, text, args.all_wide()),
                answer => answer,
            };
            if let Some(outcome) = answer {
                if args.x64() {
                    let error = self.shared.borrow().last_error;
                    let _ = memory.write_u32(teb, error);
                }
                return Some(outcome);
            }
        }
        // GetFileAttributes and FindFirstFile of a volume, the disk or a
        // device (#2014).
        if let Some(text) = name.as_str() {
            if let Some(outcome) = ipc::volume::path_call(self, memory, text, args.wide(0), args.wide(1), args.wide(2)) {
                if args.x64() {
                    let error = self.shared.borrow().last_error;
                    let _ = memory.write_u32(memory.current_tib() + native::TEB_LAST_ERROR, error);
                }
                return Some(outcome);
            }
        }
        if args.x64() {
            // Each thread has its own last error, in its TEB (where the
            // program's own GetLastError and SetLastError read and write
            // it, see native.rs).
            let thread = memory.current_thread();
            let teb = memory.current_tib();
            {
                let own = memory.read_u32(teb + native::TEB_LAST_ERROR).unwrap_or(0);
                let mut shared = self.shared.borrow_mut();
                shared.last_error = own;
                shared.sync.tebs.insert(thread, teb);
            }
            let outcome = match name.as_str().and_then(|text| sync::tls64(self, memory, teb, text, args)) {
                Some(outcome) => Some(outcome),
                None => crate::win32::high_trace::traced(memory, &dll, &name, args, |memory| x64::call(self, memory, &dll, &name, args, caller)),
            };
            // Get/SetHandleInformation of a handle nothing answered for:
            // the call fails, the program goes on (#2338).
            let outcome = outcome.or_else(|| {
                let (error, count) = name.as_str().and_then(crate::win32::no_handle::unanswered)?;
                self.shared.borrow_mut().last_error = error;
                Some(ApiOutcome::new(0, count))
            });
            let error = self.shared.borrow().last_error;
            let _ = memory.write_u32(memory.current_tib() + native::TEB_LAST_ERROR, error);
            return outcome;
        }
        if let Some(text) = name.as_str().filter(|text| sandbox::wants(text)) {
            // What confines the process (`sandbox`).
            let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
            if let Some(outcome) = sandbox::call(self, memory, &dll, text, &wide) {
                return Some(outcome);
            }
        }
        // (The console's pending events are any call's to handle; its
        // functions are asked for by name.)
        if let Some(outcome) = name.as_str().filter(|_| crate::win32::dlls::registry::console_has_pending() || may(Stage::Console)).and_then(|text| crate::win32::dlls::registry::console_call32(self, memory, text, args)) {
            return Some(outcome);
        }
        if may(Stage::Msvcrt) {
            return dlls::registry::msvcrt_call32(self, memory, &name, args);
        }
        // The C runtime functions NTDLL exports (#2255).
        if let Some(text) = name.as_str().filter(|_| may(Stage::NtdllCrt32)) {
            return dlls::registry::ntdll_crt_call32(self, memory, text, args);
        }
        // The Universal C Runtime (ucrtbase, the api-ms-win-crt-* sets):
        // the 64-bit code, through the 32-bit convention (#153).
        if may(Stage::Ucrt) {
            return dlls::registry::ucrt_call32(self, memory, name.as_str()?, args);
        }
        // The leaves whose 32-bit calls run their 64-bit code: OpenGL, WGL
        // and GLU (floats and doubles on the stack), Direct3D 11 and DXGI
        // (#66) and DirectWrite (#207), whose COM methods pop their own
        // stack slots.
        if may(Stage::LeavesWide32) {
            if let Some(outcome) = dlls::registry::wide32_call(self, memory, &dll, &name, args) {
                return outcome;
            }
        }
        // The processes running (toolhelp, PSAPI, NtQuerySystemInformation).
        if let Some(text) = name.as_str().filter(|_| may(Stage::Procs)) {
            let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
            if let Some(outcome) = procs::api::call(self, memory, text, &wide) {
                return Some(outcome);
            }
        }
        // A pipe end's file information is `ipc`'s, before the NT
        // functions' files (#1869: Crashpad's handler asks for the name
        // of the pipe it inherited).
        if let Some(text) = name.as_str().filter(|text| matches!(*text, "GetFileInformationByHandleEx" | "GetFileInformationByHandle") && ipc_for_32_bit(text, args)) {
            let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
            if let Some(outcome) = ipc::call(self, memory, text, &wide) {
                return Some(outcome);
            }
        }
        if let Some(text) = name.as_str().filter(|_| may(Stage::Nt32)) {
            let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
            return nt::call(self, memory, text, &wide);
        }
        // The leaves whose 32-bit calls run the 64-bit code after the NT
        // functions: the Task Scheduler's objects (#73) and the Windows
        // Runtime (#133), each method popping its own stack slots.
        if may(Stage::LeavesLate32) {
            if let Some(outcome) = dlls::registry::late32_call(self, memory, &dll, &name, args) {
                return outcome;
            }
        }
        if let Some(text) = name.as_str().filter(|_| may(Stage::Nt632)) {
            let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
            return nt6::call(self, memory, text, &wide);
        }
        if let Some(text) = name.as_str().filter(|text| IPC_FOR_32_BIT.contains(text) || ipc_for_32_bit(text, args)) {
            let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
            // A file another process passed on (a standard handle).
            ipc::adopt_files(self, &wide);
            if let Some(outcome) = ipc::call(self, memory, text, &wide) {
                return Some(outcome);
            }
            // This process's own handles (files, its own objects).
            match text {
                "SetHandleInformation" => return Some(ApiOutcome::new(1, 3)),
                "GetHandleInformation" => {
                    let _ = memory.write_u32(args[1], 0);
                    return Some(ApiOutcome::new(1, 2));
                }
                "PeekNamedPipe" => {
                    self.shared.borrow_mut().last_error = 6; // ERROR_INVALID_HANDLE
                    return Some(ApiOutcome::new(0, 6));
                }
                _ => {}
            }
        }
        // What only the 64-bit path's modules have: the same code, the
        // 32-bit stack (#166).
        if let Some(text) = name.as_str().filter(|_| may(Stage::X86)) {
            return x86::call(self, memory, &dll, text, args);
        }
        crate::win32::dispatch_program_routed(self, memory, &dll, &name, args, caller, route)
    }
}

/// Win32 is the environment subsystem of its processes.
impl SystemCalls for ApiContext {
    fn guard_state(&self, lock: &crate::kernel::lock::BigLock) {
        crate::win32::slow::guard_state(lock, &self.shared);
    }

    // The calls answered without the process's lock (#2372): `lockless`.
    fn lockless_code(&self, dll: &str, name: &ImportName) -> u8 {
        crate::win32::lockless::code(&self.describe(dll, name))
    }

    fn lockless_calls(&self) -> Option<std::sync::Arc<dyn crate::kernel::lockless::Calls>> {
        let waiters = self.shared.borrow().sync.address_waiters.clone();
        Some(crate::win32::lockless::shared::Shared::new(waiters))
    }

    fn windows_version(&self) -> (u32, u32, u32) {
        let version = unicode::os_version(self);
        (version.major, version.minor, version.build)
    }

    fn interrupted(&self, memory: &mut dyn GuestMemory) -> Option<u32> {
        self.shared.borrow_mut().current_thread = memory.current_thread();
        // Another process ended this one while it ran its own code (#770).
        if let Some(code) = sync::ended_by_another(self) {
            return Some(code);
        }
        crate::win32::dlls::registry::console().poll(self, memory)
    }

    fn slice_ended(&self, memory: &mut dyn GuestMemory) {
        // The thread was stopped in its own code, perhaps in a callback
        // made with the process's state in use: then it just goes on
        // (nobody else may get at that state; its next slice asks again).
        if self.shared.try_borrow_mut().is_err() || self.modules.try_borrow_mut().is_err() {
            return;
        }
        self.shared.borrow_mut().current_thread = memory.current_thread();
        sync::slice_ended(self, memory);
    }

    fn starting(&self, memory: &mut dyn GuestMemory) -> Option<u32> {
        // The PEB names the program's image (a broker reads it there).
        crate::win32::vmem::images::name_in_peb(self, memory);
        // Its ProcessParameters and FastPebLock, as Windows fills them
        // (#1999).
        crate::win32::procparams::install(self, memory);
        // What a program reads there itself: its default heap (#2908).
        crate::win32::pebfields::install(self, memory);
        // NTDLL's exports and their stubs, before anything runs (they are
        // at the same places in every process, as Windows' are: a broker
        // reads its target's stubs at its own NTDLL's addresses).
        // Then the program's own import slots: each its function's one
        // address (#2530).
        sysaddr::note_thunks(self);
        nt::ntdll_exports(self, memory);
        sysaddr::bind_imports(self, memory);
        // The images the process started with, laid out and bound: their
        // pages get their sections' rights before any of their code runs
        // (#1433).
        let bases: Vec<u32> = self.modules.borrow().iter().map(|m| m.image_base).collect();
        for base in bases {
            crate::win32::vmem::images::note_loaded(self, memory, base);
            crate::win32::vmem::images::give_rights(self, memory, base);
        }
        procs::started(self, memory);
        let pid = self.shared.borrow().pid;
        // Its first thread's initial context, for another process to read
        // and change until it runs (#1108).
        sync::note_first_start(self, memory);
        remote::open(pid);
        // Created suspended: it waits here to be resumed, doing what
        // others ask of its memory meanwhile.
        loop {
            let generation = kobj::generation();
            remote::serve(self, memory);
            if !spawn::suspended(pid) {
                break;
            }
            crate::kernel::lock::unlocked(|| kobj::wait_change(generation, std::time::Duration::from_millis(50)));
        }
        // Ended while it waited (TerminateProcess: a broker that could not
        // set it up): it does not run.
        if let Some(code) = kobj::exit_code(pid).filter(|_| kobj::terminated(pid)) {
            return Some(code);
        }
        // The UCRT DLL's start-up checks STARTUPINFO's lpReserved2 before
        // `main` (#2907).
        if kernel32::process_module_handle(self, "ucrtbase.dll").is_some_and(|h| modrefs::started_builtins(self).contains(&h)) {
            return dlls::registry::crt().ucrt_starting(self);
        }
        None
    }

    fn exception_handlers(&self) -> crate::kernel::eh::Vectored {
        nt::exception_handlers(self)
    }

    fn unhandled_exception(&self, memory: &mut dyn GuestMemory, record: u64, context: u64) {
        werfault::report(self, memory, record, context);
    }

    fn service_thunk(&self, service: u32) -> Option<u64> {
        // (Past the start of the function, where a detour of it is.)
        let width = crate::kernel::thunk::Width::of(true, self.shared.borrow().arm64);
        nt::service_thunk(self, service).map(|thunk| width.call_of(u64::from(thunk)))
    }

    fn thread_start(&self, memory: &mut dyn GuestMemory) -> Option<u64> {
        native::thread_start(self, memory).map(u64::from)
    }

    fn arg_count(&self, dll: &str, name: &ImportName) -> Option<usize> {
        let resolved = self.resolve(dll, name)?;
        arg_count(resolved.dll(), resolved.name())
    }

    fn call(
        &self,
        memory: &mut dyn GuestMemory,
        dll: &str,
        name: &ImportName,
        args: &crate::kernel::syscall::Args,
        caller: u32,
    ) -> Option<ApiOutcome> {
        // A 64-bit program's C heap calls need none of what follows (#2196).
        // Nor do its maths calls (#2860), nor any program's `fgetc` of a
        // character that is there (#2981).
        // (First of all: what the program's own `fgetc` took from a stream's
        // buffer is OTW's again while a call runs, #3030.)
        let crt_hooks = dlls::registry::crt();
        crt_hooks.getc_take_back(self, memory);
        if let Some(outcome) = crt_hooks.fast_call(self, memory, dll, name, args) {
            if crate::win32::dlls::registry::console().any_off_cpu() {
                crate::win32::dlls::registry::console().after_call(self, memory, None);
            }
            crt_hooks.getc_call_over(self, memory, false);
            return Some(outcome);
        }
        let runtime = crt_hooks.getc_runtime_call(self, dll);
        if crate::win32::dlls::registry::console().any_off_cpu() {
            self.shared.borrow_mut().sync.preempted = false;
        }
        let own = own_last_error(self, memory, args.x64());
        if let Some(error) = teb32_last_error(self, memory, args.x64()).and_then(|at| memory.read_u32(at)) {
            self.shared.borrow_mut().last_error = error;
        }
        // Whose C runtime call it is, until it says (#2481).
        let _runtime = dlls::registry::program_call(self, memory.current_thread());
        // The program's call: its A functions' paths are in the code page
        // (a call back into it from OTW's own call too, #706).
        let _code_page = crt::PathText::code_page(self, memory.current_thread());
        // An I/O call that succeeds leaves the last error as it was
        // (`overlapped_error`, #2336).
        // (As it was when the program made the call: a call made again
        // after its thread came off the CPU in it finds what its first
        // try left, GetQueuedCompletionStatus's WAIT_TIMEOUT, #2968.)
        let thread = memory.current_thread();
        let kept = name.as_str().filter(|text| crate::win32::overlapped_error::keeps(text)).map(|text| {
            let now = self.thread_error(memory, args.x64());
            crate::win32::overlapped_error::made_with(&mut self.shared.borrow_mut(), thread, text, now)
        });
        let outcome = self.call_subsystem(memory, dll, name, args, caller);
        // An access list it changed is on the drive before it is answered,
        // written without the process's lock (#3047).
        crate::win32::security::kept_writer::settle();
        if let (Some(before), Some(outcome), Some(text)) = (kept, &outcome, name.as_str()) {
            if crate::win32::overlapped_error::waits_on(&mut self.shared.borrow_mut(), thread, text, before) {
                // (Off the CPU in it: the call is not over.)
            } else if crate::win32::overlapped_error::succeeded(text, outcome.value) {
                self.set_thread_error(memory, args.x64(), before);
            }
        }
        // An event, mutex, semaphore or timer it opened: the handle has
        // the access it asked for, or is none (#2332).
        let outcome = match (outcome, name.as_str()) {
            (Some(outcome), Some(text)) => {
                let (outcome, error) = crate::win32::objaccess::opened(self, memory, text, args.all_wide(), outcome);
                if let Some(error) = error {
                    self.set_thread_error(memory, args.x64(), error);
                }
                Some(outcome)
            }
            (outcome, _) => outcome,
        };
        // An object directory's or a link's handle closed or duplicated
        // (#2334).
        if let (Some(outcome), Some(text)) = (&outcome, name.as_str()) {
            crate::win32::ntnames::after_call(self, memory, text, args.all_wide(), outcome);
        }
        // Another process ended this one meanwhile: it ends as the call
        // returns, as with ExitProcess, its program code run no more
        // (#770).
        if sync::end_if_ended_by_another(self, memory) {
            crt_hooks.getc_call_over(self, memory, runtime);
            return outcome;
        }
        // An alertable wait that ended for calls has them made on its way
        // out (#314).
        if let Some(outcome) = &outcome {
            apc::deliver(self, memory, outcome);
            // Moved by SetThreadContext while it waited in the call: it
            // goes on there now (#1570).
            sync::asleep::land(self, memory, outcome);
        }
        if let Some(at) = teb32_last_error(self, memory, args.x64()) {
            let error = self.shared.borrow().last_error;
            let _ = memory.write_u32(at, error);
        }
        if let Some(thread) = own {
            let mut shared = self.shared.borrow_mut();
            let error = shared.last_error;
            shared.sync.set_last_error_of(thread, error);
        }
        if crate::win32::dlls::registry::console().any_off_cpu() && !core::mem::take(&mut self.shared.borrow_mut().sync.preempted) {
            crate::win32::dlls::registry::console().after_call(self, memory, name.as_str());
        }
        crt_hooks.getc_call_over(self, memory, runtime);
        outcome
    }

    fn arg_count64(&self, dll: &str, name: &ImportName) -> Option<usize> {
        let resolved = self.resolve(dll, name)?;
        x64::arg_count(self, resolved.dll(), resolved.name())
    }

    fn thread_suspended(&self, id: u32) -> bool {
        sync::thread_suspended(self, id)
    }

    fn serve_requests(&self, memory: &mut dyn GuestMemory) {
        remote::serve(self, memory);
    }

    fn dlls_initialised(&self, memory: &mut dyn GuestMemory) {
        // (apc1999.c: an APC a DllMain queued to the thread has run when
        // the program's entry point does.)
        let thread = memory.current_thread();
        apc::run_due(self, memory, thread);
    }

    fn dll_initialised(&self, base: u32) {
        crate::win32::dll_notices::initialised(self, base);
    }

    fn thread_returned(&self, memory: &mut dyn GuestMemory, code: u32) -> Option<u32> {
        match crate::win32::dll_notices::thread_returns(self, memory, code) {
            crate::win32::dll_notices::Leave::Process(code) => Some(code),
            _ => None,
        }
    }

    fn first_entry(&self, entry: u64) -> u64 {
        sync::first_entry(self, entry)
    }

    fn runs_system_dll_entry(&self, name: &str) -> bool {
        crate::win32::native_dlls::overridden(name)
    }

    fn process_id(&self) -> u32 {
        self.shared.borrow().pid
    }

    fn first_thread_id(&self) -> u32 {
        let pid = self.shared.borrow().pid;
        // One process id is every program the headless runner runs at the
        // top, and each has a first thread of its own (#594).
        let id = if pid == tid::first_program() { tid::first_thread_anew(pid) } else { tid::first_thread(pid) };
        self.shared.borrow_mut().main_thread = id;
        id
    }

    fn new_thread_id(&self, _local: u32) -> u32 {
        tid::new_thread(self.shared.borrow().pid)
    }

    fn missing(&self, memory: &mut dyn GuestMemory, dll: &str, name: &ImportName) -> Option<u64> {
        if !stub_missing() {
            return None;
        }
        // (Named as the log names it: an API set as the DLL behind it.)
        let (dll, name) = match self.resolve(dll, name) {
            Some(resolved) => (resolved.dll().to_string(), resolved.name().display()),
            None => (dll.to_string(), name.display()),
        };
        Some(stubs::stub(self, memory, &dll, &name))
    }

    fn missing_called(&self, dll: &str, name: &ImportName, return_address: u64) {
        crate::win32::native_dlls::missing_called(self, &self.describe(dll, name), return_address);
    }

    fn ended(&self) {
        stubs::ended(self);
        crate::win32::dll_notices::process_ended(self);
        // What its views of files wrote is in the files, however it ended
        // (#1401: a crash, TerminateProcess from another process).
        crate::win32::mapped_file::process_ended(self.shared.borrow().pid);
        // The object directories and links only its handles held go
        // (#2334).
        crate::win32::ntnames::process_ended(self);
        // Its thread handles go from the list read without its lock (#595).
        crate::kernel::terminate::forget_process(self.shared.borrow().pid);
    }

    fn thread_exited(&self, memory: &mut dyn GuestMemory, id: u32, code: u32) {
        // (The small blocks it kept for its next `malloc`, #3028.)
        crate::win32::crt_pool::thread_exited(self, memory, id);
        sync::thread_exited(self, id, code);
        dlls::registry::crt().thread_exited(self, id);
        crate::win32::sxs::thread_exited(self, id);
    }

    fn first_thread_ended(&self, memory: &mut dyn GuestMemory, code: u32) -> u32 {
        sync::first_thread_ended(self, memory, code)
    }

    fn native_x64(&self, dll: &str, name: &ImportName) -> Option<crate::kernel::syscall::Native> {
        if self.shared.borrow().arm64 {
            return None;
        }
        let resolved = self.resolve(dll, name)?;
        let (dll, name) = (resolved.dll(), resolved.name());
        let text = name.as_str()?;
        if is_ucrt(api_set_host(dll).unwrap_or(dll)) {
            return dlls::registry::crt().ucrt_native_x64(text);
        }
        if crt_base::is_msvcrt(&dll) {
            return dlls::registry::crt().msvcrt_native_x64(text);
        }
        // KERNEL32's own, when the subsystem has the function (the slow
        // path is its system call).
        if native::is_kernel_dll(&dll) && x64::arg_count(self, &dll, &name).is_some() {
            return native::kernel_native(text);
        }
        None
    }

    fn native_x86(&self, dll: &str, name: &ImportName) -> Option<crate::kernel::syscall::Native> {
        let resolved = self.resolve(dll, name)?;
        let (dll, name) = (resolved.dll(), resolved.name());
        if is_ucrt(api_set_host(dll).unwrap_or(dll)) {
            return dlls::registry::crt().ucrt_native_x86(name.as_str()?);
        }
        if let Some(native) = name.as_str().and_then(|text| dlls::registry::crt().msvcrt_native_x86(dll, text)) {
            return Some(native);
        }
        // NTDLL's maths functions, the same way (#2489).
        if let Some(native) = name.as_str().and_then(|text| dlls::registry::crt().ntdll_crt_native_x86(dll, text)) {
            return Some(native);
        }
        match &*name {
            // An ordinal as GetProcAddress names it (`#17`).
            ImportName::Ordinal(ordinal) => native::x86_native(&dll, &format!("#{ordinal}")),
            ImportName::ByName(text) => native::x86_native(&dll, text),
        }
    }

    fn page_executable(&self, memory: &mut dyn GuestMemory, va: u64) -> Option<bool> {
        vmem::executable(self, memory, va)
    }

    fn guard_page(&self, memory: &mut dyn GuestMemory, va: u64) -> Option<u32> {
        vmem::guard::fault(self, memory, va)
    }

    fn describe(&self, dll: &str, name: &ImportName) -> String {
        match self.resolve(dll, name) {
            Some(resolved) => format!("{}!{}", resolved.dll(), resolved.name().display()),
            None => format!("{dll}!{}", name.display()),
        }
    }
}
