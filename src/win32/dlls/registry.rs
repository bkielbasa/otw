//! The DLL registry (#399, #401): the DLL families outside the core (the
//! leaves: Direct3D 11 and OpenGL, DirectWrite, GDI+, ...) tell the core
//! what they serve, so that the core's dispatch never names them.
//!
//! A call still goes the way it went when the core named each leaf in its
//! chains of `if`s (`call_subsystem`, `own_arg_count` and
//! `dispatch_with_memory` in `win32/mod.rs`, `x64::call` and
//! `x64::arg_count`): where a leaf stood in a chain, the chain now asks the
//! registered leaves, in their [`Dll::order`]. Each place a chain asks is
//! one pair of methods of [`Dll`], so the order relative to the core's own
//! steps (the sandbox first, then the C runtimes, a metafile DC's
//! recording before GDI, ...) is the one the chain has always had.
//!
//! The leaves are registered once, by what builds the system (`leaves`,
//! for the runner and the bare-metal kernel alike, before a program's image
//! is made), with an explicit list: a linker-section registry (`inventory`,
//! `linkme`) does not work on the UEFI targets built with `build-std`.
//!
//! The call path stays free of allocations (#390, #397): the registered
//! list is a slice read through a `OnceLock`, and asking it is a loop.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::OnceLock;

use crate::kernel::{pe::ImportName, syscall::Native};
use crate::win32::{ApiContext, ApiOutcome, GuestMemory, SharedState};

/// What a leaf says about a call: `None` when the call is not its (the
/// chain goes on), `Some(answer)` when it is, `answer` itself `None` when
/// the leaf has no such function (the chain ends there all the same, as
/// it did when the core asked the leaf by name).
pub type Answer<T> = Option<Option<T>>;

/// A DLL family outside the core. Every method has a default that claims
/// nothing, so a leaf implements only the places it is asked at.
pub trait Dll: Sync {
    /// The family's name (`"gdiplus"`, `"d3d11"`): for tests and traces.
    fn name(&self) -> &'static str;

    /// Where it is asked among the leaves at each place: lower first. The
    /// leaves registered so far each serve DLLs of their own, so no two
    /// claim the same call and the order among them changes nothing; it
    /// is kept as the chains had it (DirectWrite, GDI+, audio, OpenGL,
    /// Direct3D 11, the Task Scheduler, the Windows Runtime).
    fn order(&self) -> u8 {
        50
    }

    /// A 32-bit program's call that runs the leaf's 64-bit code with its
    /// arguments widened: asked in `call_subsystem` after the C runtimes
    /// and before the process list, and first in `own_arg_count`.
    fn wide32_arg_count(&self, _dll: &str, _name: &ImportName) -> Answer<usize> {
        None
    }

    /// The call of [`Dll::wide32_arg_count`].
    fn wide32_call(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _dll: &str, _name: &ImportName, _args: &[u32]) -> Answer<ApiOutcome> {
        None
    }

    /// A 32-bit call by name, the leaf's own 32-bit code: asked in
    /// `dispatch_with_memory` (and `own_arg_count`) among the DLLs served
    /// by their name, after the CryptoAPI and before VERSION.
    fn arg_count32(&self, _dll: &str, _name: &str) -> Answer<usize> {
        None
    }

    /// The call of [`Dll::arg_count32`]. `caller` is the guest return
    /// address.
    fn call32(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _dll: &str, _name: &str, _args: &[u32], _caller: u32) -> Answer<ApiOutcome> {
        None
    }

    /// A 64-bit program's call: asked in `x64::call` and `x64::arg_count`
    /// after the C runtimes, before a thread is preempted.
    fn arg_count64(&self, _dll: &str, _name: &ImportName) -> Answer<usize> {
        None
    }

    /// The call of [`Dll::arg_count64`]: `args` are the call's arguments,
    /// whole.
    fn call64(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _dll: &str, _name: &ImportName, _args: &[u64]) -> Answer<ApiOutcome> {
        None
    }

    /// The machine code a 32-bit process runs one of the leaf's functions
    /// as (a FLOAT result put on the x87 stack), instead of a plain
    /// system call.
    fn native32(&self, _dll: &str, _name: &str) -> Answer<Native> {
        None
    }

    /// Guest-callable entry points that are not a DLL's exports: COM
    /// methods by pseudo-DLL (`d3d11.dll`, `DWrite.dll`), added to the
    /// process image as `(DLL, name)`.
    fn entry_points(&self, _entries: &mut Vec<(String, String)>) {}

    /// A 32-bit import by ordinal: asked first among the ordinals in
    /// `dispatch_with_memory` and `own_arg_count` (WinSock's, COMCTL32's,
    /// CABINET's, MSI's).
    fn ordinal_arg_count(&self, _dll: &str, _ordinal: u16) -> Answer<usize> {
        None
    }

    /// The call of [`Dll::ordinal_arg_count`].
    fn ordinal_call(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _dll: &str, _ordinal: u16, _args: &[u32]) -> Answer<ApiOutcome> {
        None
    }

    /// A 32-bit program's call that runs the 64-bit code, asked after the
    /// NT functions in `call_subsystem` and `own_arg_count` (the Task
    /// Scheduler's and the Windows Runtime's objects).
    fn late32_arg_count(&self, _dll: &str, _name: &ImportName) -> Answer<usize> {
        None
    }

    /// The call of [`Dll::late32_arg_count`].
    fn late32_call(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _dll: &str, _name: &ImportName, _args: &[u32]) -> Answer<ApiOutcome> {
        None
    }

    /// A 32-bit call by its name from any DLL, asked in
    /// `dispatch_with_memory` (and `own_arg_count`) after GDI's
    /// interceptors and before XP's USER32 additions (the common
    /// controls').
    fn named32_arg_count(&self, _dll: &str, _name: &str) -> Answer<usize> {
        None
    }

    /// The call of [`Dll::named32_arg_count`].
    fn named32_call(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _dll: &str, _name: &str, _args: &[u32], _caller: u32) -> Answer<ApiOutcome> {
        None
    }

    /// A 32-bit call of a DLL served last, by the DLL's name, before the
    /// core's own DLLs (KERNEL32, USER32, GDI32, ...): WinSock's.
    fn fallback32_arg_count(&self, _dll: &str, _name: &str) -> Answer<usize> {
        None
    }

    /// The call of [`Dll::fallback32_arg_count`].
    fn fallback32_call(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _dll: &str, _name: &str, _args: &[u32], _caller: u32) -> Answer<ApiOutcome> {
        None
    }

    /// A method of one of the leaf's COM objects, or an OLE function it
    /// serves, through OLE32's (or OLEAUT32's) table (`ole`): `dll` in
    /// lower case. Asked before OLE32's own functions.
    fn ole_arg_count(&self, _dll: &str, _name: &str) -> Option<usize> {
        None
    }

    /// The call of [`Dll::ole_arg_count`], `count` its answer.
    fn ole_call(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _dll: &str, _name: &str, _args: &[u32], _count: usize) -> Answer<ApiOutcome> {
        None
    }

    /// One of the Windows 7+ functions `nt6` serves for the leaf (WinINet,
    /// WinHTTP, IP Helper, WinTrust, CryptoAPI's newer functions, URLMON):
    /// asked where `nt6` asked those modules. `a` holds the whole
    /// arguments, `count` of them at least.
    fn nt6_arg_count(&self, _name: &str) -> Option<usize> {
        None
    }

    /// The call of [`Dll::nt6_arg_count`]: its value, or None when it is
    /// not the leaf's after all (the next module is asked).
    fn nt6_call(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _name: &str, _a: &[u64]) -> Option<u64> {
        None
    }

    /// Whether a 32-bit program's call of `name` goes to `nt6` (the
    /// functions written for both).
    fn nt6_for_32_bit(&self, _name: &str) -> bool {
        false
    }

    /// CoCreateInstance of one of the leaf's classes: the HRESULT, with
    /// the object written at `out`. `iid` is the address of the IID.
    fn create_instance(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _clsid: &[u8], _outer: u32, _iid: u32, _out: u32) -> Option<u32> {
        None
    }

    /// OleCreate of one of the leaf's classes (a control embedded in its
    /// client site).
    fn ole_create(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _clsid: &[u8], _iid: u32, _site: u32, _out: u32) -> Option<u32> {
        None
    }

    /// The CLSID of a ProgID the leaf's classes have built in.
    fn class_of_progid(&self, _progid: &str) -> Option<[u8; 16]> {
        None
    }

    /// RoGetActivationFactory of one of the leaf's Windows Runtime
    /// classes: the HRESULT.
    fn activation_factory(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _class: &str, _iid: u32, _out: u32) -> Option<u64> {
        None
    }

    /// One of the leaf's window procedures (`OTW_...Proc`), for a message.
    fn window_proc(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _proc_name: &str, _hwnd: u32, _msg: u32, _wparam: u32, _lparam: u32) -> Option<u32> {
        None
    }

    /// WM_COMMAND to one of the leaf's dialogs (the color dialog):
    /// whether it was the leaf's.
    fn dialog_command(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _dialog: u32, _id: u32, _code: u32) -> bool {
        false
    }

    /// While a thread makes a call, waits or looks for messages: what the
    /// leaf has done since (sound buffers played, their events set).
    fn poll(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory) {}

    /// Whether the leaf has work under way that a waiting thread must
    /// come back for soon (sound playing).
    fn busy(&self, _ctx: &ApiContext) -> bool {
        false
    }

    /// Whether a thread that waits on none of the core's objects may go
    /// on (WinSock's `select`): None when it is not waiting for the leaf.
    fn wait_ready(&self, _shared: &mut SharedState, _thread: u32) -> Option<bool> {
        None
    }

    /// MessageBeep: played by the leaf that plays sound; whether it did.
    fn message_beep(&self, _ctx: &ApiContext) -> bool {
        false
    }

    /// The leaf's functions that call the program back many times, run
    /// as jobs (`jobs`).
    fn jobs(&self) -> &'static [crate::win32::jobs::Api] {
        &[]
    }

    /// Start the job of one of [`Dll::jobs`] on its arguments.
    fn start_job(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _api: &str, _args: &[u32]) -> Option<(Option<crate::win32::jobs::Job>, crate::win32::jobs::Action)> {
        None
    }

    /// The verified publisher of a program file (its bytes), from its
    /// Authenticode signature: for the elevation prompt.
    fn publisher(&self, _file: &[u8]) -> Option<String> {
        None
    }

    /// Another program starts in the process's place (a desktop
    /// shortcut): what of the leaf's state goes.
    fn reset_for_process(&self, _shared: &mut SharedState) {}
}

static DLLS: OnceLock<Vec<&'static dyn Dll>> = OnceLock::new();

/// Register the leaves, once, before the first program's image is made.
/// They are asked in their [`Dll::order`] (equal orders as listed). A
/// later call is ignored: there is one system, and one list.
pub fn register(dlls: &[&'static dyn Dll]) {
    DLLS.get_or_init(|| {
        let mut sorted = dlls.to_vec();
        sorted.sort_by_key(|dll| dll.order());
        sorted
    });
}

/// The registered leaves, in order. Unit tests reach the subsystem
/// without a runner, so in them the system's list is registered on first
/// use.
pub fn dlls() -> &'static [&'static dyn Dll] {
    if let Some(dlls) = DLLS.get() {
        return dlls;
    }
    #[cfg(test)]
    crate::leaves::register();
    DLLS.get().map_or(&[], Vec::as_slice)
}

/// The leaf named `name`, if registered.
pub fn named(name: &str) -> Option<&'static dyn Dll> {
    dlls().iter().copied().find(|dll| dll.name() == name)
}

/// The first leaf's answer at [`Dll::wide32_arg_count`].
pub fn wide32_arg_count(dll: &str, name: &ImportName) -> Answer<usize> {
    dlls().iter().find_map(|leaf| leaf.wide32_arg_count(dll, name))
}

/// The first leaf's answer at [`Dll::wide32_call`].
pub fn wide32_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &ImportName, args: &[u32]) -> Answer<ApiOutcome> {
    dlls().iter().find_map(|leaf| leaf.wide32_call(ctx, memory, dll, name, args))
}

/// The first leaf's answer at [`Dll::arg_count32`].
pub fn arg_count32(dll: &str, name: &str) -> Answer<usize> {
    dlls().iter().find_map(|leaf| leaf.arg_count32(dll, name))
}

/// The first leaf's answer at [`Dll::call32`].
pub fn call32(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32], caller: u32) -> Answer<ApiOutcome> {
    dlls().iter().find_map(|leaf| leaf.call32(ctx, memory, dll, name, args, caller))
}

/// The first leaf's answer at [`Dll::arg_count64`].
pub fn arg_count64(dll: &str, name: &ImportName) -> Answer<usize> {
    dlls().iter().find_map(|leaf| leaf.arg_count64(dll, name))
}

/// The first leaf's answer at [`Dll::call64`].
pub fn call64(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &ImportName, args: &[u64]) -> Answer<ApiOutcome> {
    dlls().iter().find_map(|leaf| leaf.call64(ctx, memory, dll, name, args))
}

/// The first leaf's answer at [`Dll::native32`].
pub fn native32(dll: &str, name: &str) -> Answer<Native> {
    dlls().iter().find_map(|leaf| leaf.native32(dll, name))
}

/// The first leaf's answer at [`Dll::ordinal_arg_count`].
pub fn ordinal_arg_count(dll: &str, ordinal: u16) -> Answer<usize> {
    dlls().iter().find_map(|leaf| leaf.ordinal_arg_count(dll, ordinal))
}

/// The first leaf's answer at [`Dll::ordinal_call`].
pub fn ordinal_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, ordinal: u16, args: &[u32]) -> Answer<ApiOutcome> {
    dlls().iter().find_map(|leaf| leaf.ordinal_call(ctx, memory, dll, ordinal, args))
}

/// The first leaf's answer at [`Dll::late32_arg_count`].
pub fn late32_arg_count(dll: &str, name: &ImportName) -> Answer<usize> {
    dlls().iter().find_map(|leaf| leaf.late32_arg_count(dll, name))
}

/// The first leaf's answer at [`Dll::late32_call`].
pub fn late32_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &ImportName, args: &[u32]) -> Answer<ApiOutcome> {
    dlls().iter().find_map(|leaf| leaf.late32_call(ctx, memory, dll, name, args))
}

/// The first leaf's answer at [`Dll::named32_arg_count`].
pub fn named32_arg_count(dll: &str, name: &str) -> Answer<usize> {
    dlls().iter().find_map(|leaf| leaf.named32_arg_count(dll, name))
}

/// The first leaf's answer at [`Dll::named32_call`].
pub fn named32_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32], caller: u32) -> Answer<ApiOutcome> {
    dlls().iter().find_map(|leaf| leaf.named32_call(ctx, memory, dll, name, args, caller))
}

/// The first leaf's answer at [`Dll::fallback32_arg_count`].
pub fn fallback32_arg_count(dll: &str, name: &str) -> Answer<usize> {
    dlls().iter().find_map(|leaf| leaf.fallback32_arg_count(dll, name))
}

/// The first leaf's answer at [`Dll::fallback32_call`].
pub fn fallback32_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32], caller: u32) -> Answer<ApiOutcome> {
    dlls().iter().find_map(|leaf| leaf.fallback32_call(ctx, memory, dll, name, args, caller))
}

/// The first leaf's answer at [`Dll::ole_arg_count`] (`dll` in lower case).
pub fn ole_arg_count(dll: &str, name: &str) -> Option<usize> {
    dlls().iter().find_map(|leaf| leaf.ole_arg_count(dll, name))
}

/// The call of the leaf whose [`Dll::ole_arg_count`] is `count`.
pub fn ole_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32], count: usize) -> Answer<ApiOutcome> {
    dlls().iter().find_map(|leaf| leaf.ole_call(ctx, memory, dll, name, args, count))
}

/// The first leaf's answer at [`Dll::nt6_arg_count`].
pub fn nt6_arg_count(name: &str) -> Option<usize> {
    dlls().iter().find_map(|leaf| leaf.nt6_arg_count(name))
}

/// The first leaf's value at [`Dll::nt6_call`].
pub fn nt6_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    dlls().iter().find_map(|leaf| leaf.nt6_call(ctx, memory, name, a))
}

/// Whether a leaf has `name` go to `nt6` from 32-bit programs.
pub fn nt6_for_32_bit(name: &str) -> bool {
    dlls().iter().any(|leaf| leaf.nt6_for_32_bit(name))
}

/// The first leaf's object at [`Dll::create_instance`].
pub fn create_instance(ctx: &ApiContext, memory: &mut dyn GuestMemory, clsid: &[u8], outer: u32, iid: u32, out: u32) -> Option<u32> {
    dlls().iter().find_map(|leaf| leaf.create_instance(ctx, memory, clsid, outer, iid, out))
}

/// The first leaf's object at [`Dll::ole_create`].
pub fn ole_create(ctx: &ApiContext, memory: &mut dyn GuestMemory, clsid: &[u8], iid: u32, site: u32, out: u32) -> Option<u32> {
    dlls().iter().find_map(|leaf| leaf.ole_create(ctx, memory, clsid, iid, site, out))
}

/// A leaf's built-in class for `progid`.
pub fn class_of_progid(progid: &str) -> Option<[u8; 16]> {
    dlls().iter().find_map(|leaf| leaf.class_of_progid(progid))
}

/// A leaf's activation factory for the Windows Runtime class `class`.
pub fn activation_factory(ctx: &ApiContext, memory: &mut dyn GuestMemory, class: &str, iid: u32, out: u32) -> Option<u64> {
    dlls().iter().find_map(|leaf| leaf.activation_factory(ctx, memory, class, iid, out))
}

/// A leaf's window procedure `proc_name`, for a message.
pub fn window_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, proc_name: &str, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> Option<u32> {
    dlls().iter().find_map(|leaf| leaf.window_proc(ctx, memory, proc_name, hwnd, msg, wparam, lparam))
}

/// WM_COMMAND to a leaf's dialog, by the leaf whose it is.
pub fn dialog_command(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, id: u32, code: u32) -> bool {
    dlls().iter().any(|leaf| leaf.dialog_command(ctx, memory, dialog, id, code))
}

/// Each leaf's [`Dll::poll`].
pub fn poll(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    for leaf in dlls() {
        leaf.poll(ctx, memory);
    }
}

/// Whether any leaf is [`Dll::busy`].
pub fn busy(ctx: &ApiContext) -> bool {
    dlls().iter().any(|leaf| leaf.busy(ctx))
}

/// The first leaf's answer at [`Dll::wait_ready`].
pub fn wait_ready(shared: &mut SharedState, thread: u32) -> Option<bool> {
    dlls().iter().find_map(|leaf| leaf.wait_ready(shared, thread))
}

/// MessageBeep, by the first leaf that plays it.
pub fn message_beep(ctx: &ApiContext) -> bool {
    dlls().iter().any(|leaf| leaf.message_beep(ctx))
}

/// The publisher a leaf verifies for a program file.
pub fn publisher(file: &[u8]) -> Option<String> {
    dlls().iter().find_map(|leaf| leaf.publisher(file))
}

/// Each leaf's [`Dll::reset_for_process`].
pub fn reset_for_process(shared: &mut SharedState) {
    for leaf in dlls() {
        leaf.reset_for_process(shared);
    }
}

/// Every leaf's entry points, in order.
pub fn entry_points(entries: &mut Vec<(String, String)>) {
    for leaf in dlls() {
        leaf.entry_points(entries);
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn the_leaves_are_asked_in_their_order() {
        let names: Vec<&str> = dlls().iter().map(|dll| dll.name()).collect();
        assert_eq!(names, ["dwrite", "gdiplus", "audio", "opengl", "d3d11", "msi", "net", "crypto", "comctl", "shell", "com"]);
        assert!(named("gdiplus").is_some());
        assert!(named("user32").is_none(), "the core is not a leaf");
    }

    #[test]
    fn no_two_leaves_claim_the_same_call() {
        // The order among the leaves changes nothing only while each
        // serves calls no other one does: at each place a chain asks,
        // one leaf at most claims a call.
        let mut entries = Vec::new();
        entry_points(&mut entries);
        assert!(!entries.is_empty());
        let mut calls: Vec<(String, String)> = entries;
        for (dll, name) in [
            ("DWrite.dll", "DWriteCreateFactory"),
            ("gdiplus.dll", "GdipCreatePen1"),
            ("opengl32.dll", "glBegin"),
            ("glu32.dll", "gluOrtho2D"),
            ("gdi32.dll", "SwapBuffers"),
            ("d3d11.dll", "D3D11CreateDevice"),
            ("dxgi.dll", "CreateDXGIFactory1"),
            ("dcomp.dll", "DCompositionCreateDevice"),
            ("d3dcompiler_47.dll", "D3DCompile"),
            ("winmm.dll", "waveOutOpen"),
            ("dsound.dll", "DirectSoundCreate8"),
            ("avrt.dll", "AvSetMmThreadCharacteristicsW"),
            ("msi.dll", "MsiCreateRecord"),
            ("cabinet.dll", "FDICreate"),
            ("advpack.dll", "RegInstall"),
            ("KERNEL32.dll", "OTW_MsiExec"),
            ("wsock32.dll", "socket"),
            ("ws2_32.dll", "WSAStartup"),
            ("wininet.dll", "InternetOpenW"),
            ("winhttp.dll", "WinHttpGetIEProxyConfigForCurrentUser"),
            ("iphlpapi.dll", "GetAdaptersAddresses"),
            ("urlmon.dll", "CoInternetSetFeatureEnabled"),
            ("ADVAPI32.dll", "CryptAcquireContextA"),
            ("bcrypt.dll", "BCryptDestroyHash"),
            ("wintrust.dll", "WinVerifyTrust"),
            ("crypt32.dll", "CertOpenStore"),
            ("COMCTL32.dll", "ImageList_Create"),
            ("comctl32.dll", "PropertySheetA"),
            ("ole32.dll", "ShellLinkW_GetPath"),
            ("comdlg32.dll", "ChooseColorA"),
            ("SHELL32.dll", "SHCreateItemFromParsingName"),
            ("ole32.dll", "CreateStreamOnHGlobal"),
            ("ole32.dll", "CreateBindCtx"),
            ("oleaut32.dll", "OleLoadPicturePath"),
        ] {
            calls.push((dll.to_owned(), name.to_owned()));
        }
        for (dll, name) in &calls {
            let import = ImportName::ByName(name.clone());
            let lower = dll.to_ascii_lowercase();
            let claim = |ask: &dyn Fn(&dyn Dll) -> bool| dlls().iter().filter(|leaf| ask(**leaf)).count();
            let places = [
                claim(&|leaf| leaf.wide32_arg_count(dll, &import).is_some()),
                claim(&|leaf| leaf.arg_count32(dll, name).is_some()),
                claim(&|leaf| leaf.arg_count64(dll, &import).is_some()),
                claim(&|leaf| leaf.late32_arg_count(dll, &import).is_some()),
                claim(&|leaf| leaf.named32_arg_count(dll, name).is_some()),
                claim(&|leaf| leaf.fallback32_arg_count(dll, name).is_some()),
                claim(&|leaf| leaf.ole_arg_count(&lower, name).is_some()),
                claim(&|leaf| leaf.nt6_arg_count(name).is_some()),
            ];
            assert!(places.iter().all(|&leaves| leaves <= 1), "{dll}!{name}: {places:?}");
            assert!(places.iter().any(|&leaves| leaves == 1), "{dll}!{name}: no leaf serves it");
            // A 32-bit program's call goes to one place.
            let for_32_bit = places[0] + places[1] + places[3] + places[4] + places[5] + places[6] + places[7];
            assert!(for_32_bit <= 1 || (places[7] == 1 && for_32_bit == 2), "{dll}!{name}: {places:?}");
        }
    }

    #[test]
    fn asking_the_leaves_about_a_call_of_the_core_allocates_nothing() {
        // Every call of the core's own DLLs now asks the leaves first at
        // their places in the chains: that must stay free of allocations
        // (#390, #397).
        let _ = dlls();
        for (dll, name) in [("KERNEL32.dll", "GetTickCount"), ("USER32.dll", "PeekMessageW"), ("gdi32.dll", "BitBlt")] {
            let import = ImportName::ByName(name.into());
            let (answers, made) = crate::kernel::sized::TestHeap::counted(|| {
                (wide32_arg_count(dll, &import), arg_count32(dll, name), arg_count64(dll, &import), native32(dll, name).is_some())
            });
            assert_eq!(answers, (None, None, None, false), "{dll}!{name}");
            assert_eq!(made, 0, "{dll}!{name}");
            let lower = dll.to_ascii_lowercase();
            let (answers, made) = crate::kernel::sized::TestHeap::counted(|| {
                (
                    late32_arg_count(dll, &import),
                    named32_arg_count(dll, name),
                    fallback32_arg_count(dll, name),
                    ole_arg_count(&lower, name),
                    nt6_arg_count(name),
                    nt6_for_32_bit(name),
                    ordinal_arg_count(dll, 1),
                )
            });
            assert_eq!(answers, (None, None, None, None, None, false, None), "{dll}!{name}");
            assert_eq!(made, 0, "{dll}!{name}: the other places");
        }
    }
}
