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
use crate::win32::{kobj::LeafObject, nt6::classobj::Class, ApiContext, ApiOutcome, GuestMemory, SharedState};

pub use super::console_hooks::{console, register_console, ConsoleHooks, NoConsoleHooks};
pub use super::crt_hooks::{crt, program_call, register_crt, CrtHooks, NoCrtHooks, ProgramCallMark};
pub use super::menu_hooks::{
    draw_menu_line, menu, register_menu, write_bar_info, BarInfo, KeyStart, MenuHooks, MenuLine,
    NoMenuHooks, BAR_ITEM_PAD,
};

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

    /// Method `slot` of `object` (its vtable's index) that OTW itself
    /// calls (`nt6::olestg`'s IStorage::Stat, a stream's Read, ...) when
    /// `object` is one of the leaf's own: its HRESULT, the call served
    /// here rather than through the program's processor. `args` follow
    /// `this`, whole. None when the object is not the leaf's.
    fn own_method(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _object: u64, _slot: u32, _args: &[u64]) -> Option<u64> {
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

    /// The leaf's classes, each with the DLL Windows has it in: those
    /// [`Dll::create_instance`] makes objects of, and no others (#2488).
    fn classes(&self) -> Vec<Class> {
        Vec::new()
    }

    /// Whether an object of the classes the leaf has of `dll` (its file's
    /// name in lower case) is there, for its DllCanUnloadNow. Asked only
    /// of a DLL whose answer goes by its objects.
    fn has_objects(&self, _ctx: &ApiContext, _dll: &str) -> bool {
        false
    }

    /// CoCreateInstance of one of the leaf's classes: the HRESULT, with
    /// the object written at `out`. `iid` is the address of the IID.
    /// `iid` and `out` are below 4 GiB (OTW's own copies when a 64-bit
    /// program's are above, [`create_instance`]); `outer`, the program's
    /// controlling unknown, whole.
    fn create_instance(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _clsid: &[u8], _outer: u64, _iid: u32, _out: u32) -> Option<u32> {
        None
    }

    /// OleCreate of one of the leaf's classes (a control embedded in its
    /// client site, whole; `iid` and `out` as for `create_instance`).
    fn ole_create(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _clsid: &[u8], _iid: u32, _site: u64, _out: u32) -> Option<u32> {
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

    /// WM_NOTIFY or one of WM_USER + 100 to + 106 to one of the leaf's
    /// dialogs (SHBrowseForFolder's, #2264), its parameters whole: its
    /// answer, or None when the leaf has none.
    fn dialog_message(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _dialog: u32, _msg: u32, _wparam: u64, _lparam: u64) -> Option<u32> {
        None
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

    /// How long until a thread in the leaf's wait (`wait_ready`) goes on
    /// by time alone, in milliseconds (`Some(None)`: no time limit); None
    /// when it is not waiting for the leaf (#2251).
    fn wait_due(&self, _shared: &mut SharedState, _thread: u32) -> Option<Option<u64>> {
        None
    }

    /// Whether the leaf has waits that socket activity ends
    /// (`kobj::socket_activity`: selected sockets, receives under way, a
    /// thread off the CPU in `select`): a waiting thread of the process
    /// then sleeps until there is some, and runs the leaf's poll (#2254).
    fn socket_waits(&self, _ctx: &ApiContext) -> bool {
        false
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

    /// Whether the built-in program `file` (MSIEXEC.EXE) that the leaf
    /// runs is a 64-bit process for `command_line` (started in
    /// `directory`): as wide as what it is given (#535); `None` when that
    /// does not say (`spawn::builtin_is64`).
    fn builtin_is64(&self, _file: &str, _command_line: &[u8], _directory: &[u8]) -> Option<bool> {
        None
    }

    /// A line of GDI's text with characters of a complex script, linked
    /// to its fonts, shaped as the language pack shapes it (`lpk`): the
    /// shaper's (Uniscribe's) answer, None when the leaf shapes nothing.
    /// The network redirector the leaf provides (#479): UNC paths and
    /// mapped drive letters in the file functions (`netfs`).
    fn redirector(&self) -> Option<&'static dyn crate::win32::netfs::Redirector> {
        None
    }

    /// The HTTPS client DNS over HTTPS asks through (#526), when the
    /// leaf has one (`netcfg::doh`).
    fn doh_transport(&self) -> Option<&'static dyn crate::win32::netcfg::doh::Transport> {
        None
    }

    fn shape_line(&self, _linked: &crate::win32::ttfont::Linked, _units: &[u16], _how: &crate::win32::lpk::Shaping) -> Option<crate::win32::lpk::Line> {
        None
    }

    /// CreateIoCompletionPort of `handle`, if it is one of the leaf's (a
    /// socket, #1247; `None` if not: the core refuses the handles no one
    /// owns with ERROR_INVALID_HANDLE). `port_exists`: the port given is
    /// one, or a new one is to be made. `Ok` when it binds (the leaf
    /// remembers it), else the error Windows gives (#1251).
    fn bind_to_port(&self, _ctx: &ApiContext, _handle: u32, _port_exists: bool) -> Option<Result<(), u32>> {
        None
    }

    /// Whether `handle` is one of the leaf's that does overlapped I/O (a
    /// socket made with it: `Some(true)`; without: `Some(false)`), for
    /// SetFileCompletionNotificationModes (#1517). `None`: not the leaf's.
    fn overlapped_handle(&self, _ctx: &ApiContext, _handle: u32) -> Option<bool> {
        None
    }

    /// The leaf's `handle` (a socket) is now bound to this process's
    /// `port` with `key` (#1574): what another process that has it too
    /// posts its I/O's packets to.
    fn bound_to_port(&self, _ctx: &ApiContext, _handle: u32, _port: u32, _key: u64) {}

    /// The port another process bound the leaf's `handle` to (that
    /// process, the port, the key; a socket it shares with this one,
    /// #1574). `None`: bound by no other process, or not the leaf's.
    fn port_elsewhere(&self, _ctx: &ApiContext, _handle: u32) -> Option<(u32, u32, u64)> {
        None
    }

    /// CancelIo (`overlapped` None) or CancelIoEx of the leaf's `handle`
    /// (#1517): whether anything was cancelled. `None`: not the leaf's.
    /// The OVERLAPPED is whole: a 64-bit program's may be above 4 GiB
    /// (#1979).
    fn cancel_io(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _handle: u32, _overlapped: Option<u64>) -> Option<bool> {
        None
    }

    /// CancelSynchronousIo of `thread` (#1579): whether a blocking call
    /// of the leaf's it was in is cancelled.
    fn cancel_thread(&self, _ctx: &ApiContext, _thread: u32) -> bool {
        false
    }

    /// Whether the leaf's `handle` has the I/O of `overlapped` under way,
    /// to end when the leaf's [`Dll::poll`] sees it end (#1517); the
    /// OVERLAPPED whole (#1979).
    fn io_pending(&self, _ctx: &ApiContext, _handle: u32, _overlapped: u64) -> bool {
        false
    }

    /// NtCreateFile or NtOpenFile of a device of the leaf's by its native
    /// path (`\Device\Afd\..`, #2289; `synchronous`: opened with
    /// FILE_SYNCHRONOUS_IO_ALERT or _NONALERT): its handle, or the
    /// NTSTATUS it fails with. `None`: not the leaf's.
    fn open_device(&self, _ctx: &ApiContext, _native: &str, _synchronous: bool) -> Option<Result<u32, u32>> {
        None
    }

    /// KERNEL32's `name` ([`handle_call`]'s) of a handle of the leaf's
    /// that stands in for its own object (a socket used as a file:
    /// ReadFile, WriteFile, GetFileType, CloseHandle, DuplicateHandle,
    /// #1529): its outcome, the last error set. `None`: not the leaf's.
    fn handle_call(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _name: &str, _args: &[u64]) -> Option<ApiOutcome> {
        None
    }

    /// The leaf's object behind this process's `handle` (a socket), to
    /// give another process (#1551: DuplicateHandle into it, inheritance,
    /// a child's standard handle): its kind and the object, which the
    /// receiving process's leaf takes in ([`Dll::take_in`]).
    fn share(&self, _ctx: &ApiContext, _handle: u32) -> Option<(&'static str, LeafObject)> {
        None
    }

    /// The leaf's handles of this process a child started with
    /// bInheritHandles gets at their numbers (#1551: its inheritable
    /// sockets that are no `kobj` handles, which go as those do).
    fn inheritable(&self, _ctx: &ApiContext) -> Vec<u32> {
        Vec::new()
    }

    /// Take in, as this process's `handle`, the object of `kind` another
    /// process gave it (#1551): whether it was the leaf's.
    fn take_in(&self, _ctx: &ApiContext, _handle: u32, _kind: &str, _object: &LeafObject) -> bool {
        false
    }

    /// The C runtime's read of up to `length` bytes of the leaf's `handle`
    /// (a socket as a standard handle, #1551): what was read, `Some(None)`
    /// when it failed; `None`: not the leaf's.
    fn stream_read(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _handle: u32, _length: usize) -> Option<Option<Vec<u8>>> {
        None
    }

    /// The C runtime's write of `bytes` to the leaf's `handle`, as
    /// [`Dll::stream_read`]: how many went.
    fn stream_write(&self, _ctx: &ApiContext, _handle: u32, _bytes: &[u8]) -> Option<Option<usize>> {
        None
    }

    /// The file object a wait on the leaf's `handle` waits for (a socket's,
    /// #1552: `sync::set_file_signalled` keeps its event), with whether its
    /// event is set while no I/O has said; `None`: not the leaf's.
    fn file_object(&self, _ctx: &ApiContext, _handle: u32) -> Option<(u32, bool)> {
        None
    }

    /// Built-in programs (`apps`: `OTW_Notepad`, `OTW_Calc`, #2821): the
    /// argument count of `name`, if the leaf serves it.
    fn apps_arg_count(&self, _name: &str) -> Option<usize> {
        None
    }

    /// The call of [`Dll::apps_arg_count`].
    fn apps_call(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _name: &str, _args: &[u32]) -> Option<ApiOutcome> {
        None
    }

    /// COMDLG32's functions served by DLL name (`comdlg32.dll`, #2821):
    /// the argument count of `name`.
    fn comdlg_arg_count(&self, _name: &str) -> Option<usize> {
        None
    }

    /// The call of [`Dll::comdlg_arg_count`].
    fn comdlg_call(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _name: &ImportName, _args: &[u32]) -> Option<ApiOutcome> {
        None
    }

    /// Common dialog functions served by name from any DLL at
    /// `Stage::XpUser` (`GetOpenFileNameW`, `GetSaveFileNameW`,
    /// `ChooseFontW`, #2821).
    fn xp_dialog_arg_count(&self, _name: &str) -> Option<usize> {
        None
    }

    /// The call of [`Dll::xp_dialog_arg_count`].
    fn xp_dialog_call(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _name: &str, _args: &[u32]) -> Option<ApiOutcome> {
        None
    }

    /// Default dialog-procedure message handling for one of the leaf's
    /// common dialogs (`filedlg`, `fontdlg`, `printdlg`, #2821).
    fn def_dlg_message(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _dialog: u32, _msg: u32, _wparam: u32, _lparam: u32) -> Option<u32> {
        None
    }

    /// Install the leaf's built-in programs on drive C: (`root`).
    fn install_drive(&self, _root: &std::path::Path) {}

    /// UxTheme's named functions (`uxtheme`, #2821): argument count of
    /// `name`.
    fn uxtheme_arg_count(&self, _name: &str) -> Option<usize> {
        None
    }

    /// The call of [`Dll::uxtheme_arg_count`].
    fn uxtheme_call(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _name: &str, _args: &[u32]) -> Option<ApiOutcome> {
        None
    }

    /// UxTheme's ordinal-only dark-mode exports (`uxtheme::ordinal_name`,
    /// #1029, #2821).
    fn uxtheme_ordinal_name(&self, _dll: &str, _ordinal: u16) -> Option<&'static str> {
        None
    }

    /// Argument count of a [`Dll::uxtheme_ordinal_name`] export.
    fn uxtheme_ordinal_arg_count(&self, _name: &str) -> Option<usize> {
        None
    }

    /// The call of [`Dll::uxtheme_ordinal_arg_count`].
    fn uxtheme_ordinal_call(&self, _ctx: &ApiContext, _name: &str, _args: &[u32]) -> Option<ApiOutcome> {
        None
    }

    /// Named exports imported by ordinal (`uxtheme.dll` #47 / #61, #2069,
    /// #2821).
    fn named_ordinal(&self, _dll: &str, _ordinal: u16) -> Option<&'static str> {
        None
    }

    /// USER32's menu and dialog/control functions (`menu`, `controls`,
    /// #2821): argument count of `name`.
    fn user_arg_count(&self, _name: &str) -> Option<usize> {
        None
    }

    /// The call of [`Dll::user_arg_count`].
    fn user_call(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _name: &str, _args: &[u32], _count: usize, _caller: u32) -> Option<ApiOutcome> {
        None
    }

    /// Show a modal message box (`MessageBoxA`, `MessageBoxW`,
    /// `MessageBoxIndirectA/W`, #2821).
    #[allow(clippy::too_many_arguments)]
    fn message_box(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _owner: u32, _text: &[u16], _caption: &[u16], _kind: u32, _wide: bool) -> Option<u32> {
        None
    }

    /// DefFrameProc's MDI "More Windows..." modal dialog (#1554, #2821):
    /// whether the leaf handled it.
    fn mdi_more_windows(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _frame: u32, _client: u32) -> bool {
        false
    }

    fn console_intercepts(&self, _name: &str) -> bool { false }
    fn console_arg_count(&self, _name: &str) -> Option<usize> { None }
    fn console_call32(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _name: &str, _args: &crate::kernel::syscall::Args) -> Option<ApiOutcome> { None }
    fn console_call_any(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _name: &str, _args: &[u64]) -> Option<ApiOutcome> { None }
    fn console_has_pending(&self) -> bool { false }
    fn ucrt_conio_arg_count(&self, _name: &str) -> Option<usize> { None }
    fn ucrt_conio_call(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _name: &str, _args: &[u64]) -> Option<ApiOutcome> { None }
    fn system_program_call(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _name: &str) -> Option<u32> { None }

    fn ucrt_arg_count32(&self, _name: &str) -> Option<usize> { None }
    fn ucrt_call32(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _name: &str, _args: &[u32]) -> Option<ApiOutcome> { None }
    fn ucrt_arg_count64(&self, _name: &str) -> Option<usize> { None }
    fn ucrt_call64(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _name: &str, _args: &[u64]) -> Option<ApiOutcome> { None }
    fn msvcrt_arg_count32(&self, _name: &str) -> Option<usize> { None }
    fn msvcrt_call32(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _name: &ImportName, _args: &[u32]) -> Option<ApiOutcome> { None }
    fn msvcrt_arg_count64(&self, _name: &str) -> Option<usize> { None }
    fn msvcrt_call64(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _name: &str, _args: &[u64]) -> Option<ApiOutcome> { None }
    fn ntdll_crt_serves32(&self, _dll: &str, _name: &str) -> bool { false }
    fn ntdll_crt_arg_count32(&self, _name: &str) -> Option<usize> { None }
    fn ntdll_crt_call32(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _name: &str, _args: &[u32]) -> Option<ApiOutcome> { None }
    fn ntdll_crt_serves64(&self, _dll: &str, _name: &str) -> bool { false }
    fn ntdll_crt_only_x86(&self, _dll: &str, _name: &str) -> bool { false }
    fn ntdll_crt_arg_count64(&self, _name: &str) -> Option<usize> { None }
    fn ntdll_crt_call64(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _name: &str, _args: &[u64]) -> Option<ApiOutcome> { None }
    fn msvcrt20_arg_count(&self, _name: &str) -> Option<usize> { None }
    fn msvcrt20_call(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _name: &ImportName, _args: &[u32]) -> Option<ApiOutcome> { None }
}


/// The first leaf's answer at [`Dll::uxtheme_arg_count`].
pub fn uxtheme_arg_count(name: &str) -> Option<usize> {
    dlls().iter().find_map(|leaf| leaf.uxtheme_arg_count(name))
}

/// The first leaf's answer at [`Dll::uxtheme_call`].
pub fn uxtheme_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    dlls().iter().find_map(|leaf| leaf.uxtheme_call(ctx, memory, name, args))
}

/// The first leaf's answer at [`Dll::uxtheme_ordinal_name`].
pub fn uxtheme_ordinal_name(dll: &str, ordinal: u16) -> Option<&'static str> {
    dlls().iter().find_map(|leaf| leaf.uxtheme_ordinal_name(dll, ordinal))
}

/// The first leaf's answer at [`Dll::uxtheme_ordinal_arg_count`].
pub fn uxtheme_ordinal_arg_count(name: &str) -> Option<usize> {
    dlls().iter().find_map(|leaf| leaf.uxtheme_ordinal_arg_count(name))
}

/// The first leaf's answer at [`Dll::uxtheme_ordinal_call`].
pub fn uxtheme_ordinal_call(ctx: &ApiContext, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    dlls().iter().find_map(|leaf| leaf.uxtheme_ordinal_call(ctx, name, args))
}

/// The first leaf's answer at [`Dll::named_ordinal`].
pub fn named_ordinal(dll: &str, ordinal: u16) -> Option<&'static str> {
    dlls().iter().find_map(|leaf| leaf.named_ordinal(dll, ordinal))
}

/// The first leaf's answer at [`Dll::user_arg_count`].
pub fn user_arg_count(name: &str) -> Option<usize> {
    dlls().iter().find_map(|leaf| leaf.user_arg_count(name))
}

/// The first leaf's answer at [`Dll::user_call`].
pub fn user_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32], count: usize, caller: u32) -> Option<ApiOutcome> {
    dlls().iter().find_map(|leaf| leaf.user_call(ctx, memory, name, args, count, caller))
}

/// The first leaf's answer at [`Dll::message_box`].
pub fn message_box(ctx: &ApiContext, memory: &mut dyn GuestMemory, owner: u32, text: &[u16], caption: &[u16], kind: u32, wide: bool) -> Option<u32> {
    dlls().iter().find_map(|leaf| leaf.message_box(ctx, memory, owner, text, caption, kind, wide))
}

/// [`message_box`], returning `1` (`IDOK`) when no leaf serves message boxes.
pub fn message_box_wide(ctx: &ApiContext, memory: &mut dyn GuestMemory, owner: u32, text: &[u16], caption: &[u16], kind: u32, wide: bool) -> u32 {
    message_box(ctx, memory, owner, text, caption, kind, wide).unwrap_or(1)
}

/// ANSI [`message_box_wide`], through the code page.
pub fn message_box_ansi(ctx: &ApiContext, memory: &mut dyn GuestMemory, owner: u32, text: &[u8], caption: &[u8], kind: u32) -> u32 {
    let (text, caption) = (crate::win32::unicode::ansi_to_wide(text), crate::win32::unicode::ansi_to_wide(caption));
    message_box_wide(ctx, memory, owner, &text, &caption, kind, false)
}

/// UTF-8 [`message_box_wide`] for OTW's own built-in tools (`regsvr32`).
pub fn message_box_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, owner: u32, text: &str, caption: &str, kind: u32) -> u32 {
    let units = |t: &str| t.encode_utf16().collect::<Vec<u16>>();
    message_box_wide(ctx, memory, owner, &units(text), &units(caption), kind, true)
}

/// [`Dll::mdi_more_windows`] of the first leaf that serves it.
pub fn mdi_more_windows(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32, client: u32) -> bool {
    dlls().iter().any(|leaf| leaf.mdi_more_windows(ctx, memory, frame, client))
}

/// The first leaf's answer at [`Dll::apps_arg_count`].
pub fn apps_arg_count(name: &str) -> Option<usize> {
    dlls().iter().find_map(|leaf| leaf.apps_arg_count(name))
}

/// The first leaf's answer at [`Dll::apps_call`].
pub fn apps_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    dlls().iter().find_map(|leaf| leaf.apps_call(ctx, memory, name, args))
}

/// The first leaf's answer at [`Dll::comdlg_arg_count`].
pub fn comdlg_arg_count(name: &str) -> Option<usize> {
    dlls().iter().find_map(|leaf| leaf.comdlg_arg_count(name))
}

/// The first leaf's answer at [`Dll::comdlg_call`].
pub fn comdlg_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &ImportName, args: &[u32]) -> Option<ApiOutcome> {
    dlls().iter().find_map(|leaf| leaf.comdlg_call(ctx, memory, name, args))
}

/// The first leaf's answer at [`Dll::xp_dialog_arg_count`].
pub fn xp_dialog_arg_count(name: &str) -> Option<usize> {
    dlls().iter().find_map(|leaf| leaf.xp_dialog_arg_count(name))
}

/// The first leaf's answer at [`Dll::xp_dialog_call`].
pub fn xp_dialog_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    dlls().iter().find_map(|leaf| leaf.xp_dialog_call(ctx, memory, name, args))
}

/// The first leaf's answer at [`Dll::def_dlg_message`].
pub fn def_dlg_message(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, msg: u32, wparam: u32, lparam: u32) -> Option<u32> {
    dlls().iter().find_map(|leaf| leaf.def_dlg_message(ctx, memory, dialog, msg, wparam, lparam))
}

/// Each leaf's [`Dll::install_drive`].
pub fn install_drives(root: &std::path::Path) {
    for leaf in dlls() {
        leaf.install_drive(root);
    }
}

/// [`Dll::file_object`] of the leaf whose `handle` is.
pub fn file_object(ctx: &ApiContext, handle: u32) -> Option<(u32, bool)> {
    dlls().iter().find_map(|leaf| leaf.file_object(ctx, handle))
}

/// [`Dll::share`] of the leaf whose `handle` is.
pub fn share(ctx: &ApiContext, handle: u32) -> Option<(&'static str, LeafObject)> {
    dlls().iter().find_map(|leaf| leaf.share(ctx, handle))
}

/// Every leaf's [`Dll::inheritable`] handles.
pub fn inheritable(ctx: &ApiContext) -> Vec<u32> {
    dlls().iter().flat_map(|leaf| leaf.inheritable(ctx)).collect()
}

/// [`Dll::take_in`] by the leaf whose `kind` of object it is.
pub fn take_in(ctx: &ApiContext, handle: u32, kind: &str, object: &LeafObject) -> bool {
    dlls().iter().any(|leaf| leaf.take_in(ctx, handle, kind, object))
}

/// [`Dll::stream_read`] of the leaf whose `handle` is.
pub fn stream_read(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, length: usize) -> Option<Option<Vec<u8>>> {
    dlls().iter().find_map(|leaf| leaf.stream_read(ctx, memory, handle, length))
}

/// [`Dll::stream_write`] of the leaf whose `handle` is.
pub fn stream_write(ctx: &ApiContext, handle: u32, bytes: &[u8]) -> Option<Option<usize>> {
    dlls().iter().find_map(|leaf| leaf.stream_write(ctx, handle, bytes))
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

/// The registered leaves, in order (none in the core's own unit tests;
/// `otw-vm`'s register the system's list before they start).
pub fn dlls() -> &'static [&'static dyn Dll] {
    DLLS.get().map_or(&[], Vec::as_slice)
}

/// The leaf named `name`, if registered.
pub fn named(name: &str) -> Option<&'static dyn Dll> {
    dlls().iter().copied().find(|dll| dll.name() == name)
}

/// CreateIoCompletionPort of a leaf's `handle` ([`Dll::bind_to_port`]).
pub fn bind_to_port(ctx: &ApiContext, handle: u32, port_exists: bool) -> Option<Result<(), u32>> {
    dlls().iter().find_map(|leaf| leaf.bind_to_port(ctx, handle, port_exists))
}

/// [`Dll::overlapped_handle`] of the leaf whose `handle` is.
pub fn overlapped_handle(ctx: &ApiContext, handle: u32) -> Option<bool> {
    dlls().iter().find_map(|leaf| leaf.overlapped_handle(ctx, handle))
}

/// [`Dll::cancel_io`] of the leaf whose `handle` is.
pub fn cancel_io(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, overlapped: Option<u64>) -> Option<bool> {
    dlls().iter().find_map(|leaf| leaf.cancel_io(ctx, memory, handle, overlapped))
}

/// [`Dll::bound_to_port`] of every leaf.
pub fn bound_to_port(ctx: &ApiContext, handle: u32, port: u32, key: u64) {
    for leaf in dlls() {
        leaf.bound_to_port(ctx, handle, port, key);
    }
}

/// [`Dll::port_elsewhere`] of the leaf whose `handle` is.
pub fn port_elsewhere(ctx: &ApiContext, handle: u32) -> Option<(u32, u32, u64)> {
    dlls().iter().find_map(|leaf| leaf.port_elsewhere(ctx, handle))
}

/// [`Dll::cancel_thread`] of every leaf: whether any cancelled a call.
pub fn cancel_thread(ctx: &ApiContext, thread: u32) -> bool {
    dlls().iter().fold(false, |any, leaf| leaf.cancel_thread(ctx, thread) | any)
}

/// Whether a leaf has `handle`'s I/O of `overlapped` under way.
pub fn io_pending(ctx: &ApiContext, handle: u32, overlapped: u64) -> bool {
    dlls().iter().any(|leaf| leaf.io_pending(ctx, handle, overlapped))
}

/// [`Dll::open_device`] of the leaf whose device `native` names.
pub fn open_device(ctx: &ApiContext, native: &str, synchronous: bool) -> Option<Result<u32, u32>> {
    dlls().iter().find_map(|leaf| leaf.open_device(ctx, native, synchronous))
}

/// KERNEL32's handle calls a leaf's stand-in may answer, and the place
/// of their handle (DuplicateHandle's only from this process).
fn stand_in_arg(name: &str, args: &[u64]) -> Option<usize> {
    match name {
        "ReadFile" | "WriteFile" | "GetFileType" | "CloseHandle" | "FlushFileBuffers" | "GetFileSize" | "GetFileSizeEx" | "SetFilePointer" | "SetFilePointerEx"
        | "GetHandleInformation" | "SetHandleInformation" | "NtQueryObject" | "GetFinalPathNameByHandleW" | "GetFileInformationByHandleEx"
        | "GetFileInformationByHandle" | "SetFileInformationByHandle" => Some(0),
        "DuplicateHandle" if args.first().is_some_and(|&process| process as u32 == u32::MAX) => Some(1),
        _ => None,
    }
}

/// Whether KERNEL32's `name` is a handle call of a stand-in
/// (`SharedState::stand_ins`), one a leaf may answer ([`handle_call`]);
/// false at once for every other handle (a file's, a pipe's: one look in
/// the stand-ins).
pub fn is_stand_in_call(ctx: &ApiContext, name: &str, args: &[u64]) -> bool {
    stand_in_arg(name, args)
        .and_then(|at| args.get(at))
        .is_some_and(|&handle| handle <= u64::from(u32::MAX) && ctx.shared.borrow().stand_ins.contains_key(&(handle as u32)))
}

/// [`Dll::handle_call`] of the leaf whose stand-in the call's handle is
/// ([`is_stand_in_call`] first).
pub fn handle_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<ApiOutcome> {
    dlls().iter().find_map(|leaf| leaf.handle_call(ctx, memory, name, args))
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

/// The leaf whose object `object` is: its [`Dll::own_method`] answer.
pub fn own_method(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, slot: u32, args: &[u64]) -> Option<u64> {
    dlls().iter().find_map(|leaf| leaf.own_method(ctx, memory, object, slot, args))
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
/// The first registered leaf's redirector (`netfs`).
pub fn redirector() -> Option<&'static dyn crate::win32::netfs::Redirector> {
    dlls().iter().find_map(|leaf| leaf.redirector())
}

/// The first registered leaf's DNS-over-HTTPS client (`netcfg::doh`).
pub fn doh_transport() -> Option<&'static dyn crate::win32::netcfg::doh::Transport> {
    dlls().iter().find_map(|leaf| leaf.doh_transport())
}

pub fn nt6_for_32_bit(name: &str) -> bool {
    dlls().iter().any(|leaf| leaf.nt6_for_32_bit(name))
}

/// Every leaf's classes ([`Dll::classes`]).
pub fn classes() -> Vec<Class> {
    dlls().iter().flat_map(|leaf| leaf.classes()).collect()
}

/// Whether a leaf has objects of `dll` ([`Dll::has_objects`]).
pub fn has_objects(ctx: &ApiContext, dll: &str) -> bool {
    dlls().iter().any(|leaf| leaf.has_objects(ctx, dll))
}

/// The first leaf's object at [`Dll::create_instance`]: the program's
/// IID and out pointer whole (a 64-bit program's may be above 4 GiB,
/// #1653, through [`staged`]). Only of a class in the record
/// (`nt6::classobj::of`).
pub fn create_instance(ctx: &ApiContext, memory: &mut dyn GuestMemory, clsid: &[u8], outer: u64, iid: u64, out: u64) -> Option<u32> {
    crate::win32::nt6::classobj::of(ctx, clsid)?;
    staged(ctx, memory, iid, out, |memory, iid, out| dlls().iter().find_map(|leaf| leaf.create_instance(ctx, memory, clsid, outer, iid, out)))
}

/// The first leaf's object at [`Dll::ole_create`], as [`create_instance`].
pub fn ole_create(ctx: &ApiContext, memory: &mut dyn GuestMemory, clsid: &[u8], iid: u64, site: u64, out: u64) -> Option<u32> {
    staged(ctx, memory, iid, out, |memory, iid, out| dlls().iter().find_map(|leaf| leaf.ole_create(ctx, memory, clsid, iid, site, out)))
}

/// A leaf's call given the program's IID and out pointer (each whole):
/// as they are when below 4 GiB; else the IID copied into OTW's memory
/// and a pointer slot of OTW's given instead, the pointer the leaf put
/// there written at the program's whole address afterwards (#1653).
fn staged<R>(ctx: &ApiContext, memory: &mut dyn GuestMemory, iid: u64, out: u64, call: impl FnOnce(&mut dyn GuestMemory, u32, u32) -> Option<R>) -> Option<R> {
    use crate::win32::nt6::typeinfo::{read_ptr, write_ptr};
    let (low_iid, low_out) = (u32::try_from(iid), u32::try_from(out));
    if let (Ok(iid), Ok(out)) = (low_iid, low_out) {
        return call(memory, iid, out);
    }
    let block = ctx.shared.borrow_mut().heap.alloc(24)?;
    let iid_at = low_iid.unwrap_or_else(|_| {
        let guid = memory.read_bytes_at(iid, 16).unwrap_or_else(|| vec![0; 16]);
        let _ = memory.write_bytes(block, &guid);
        block
    });
    let out_at = low_out.unwrap_or_else(|_| {
        let _ = memory.write_bytes(block + 16, &[0; 8]);
        block + 16
    });
    let result = call(memory, iid_at, out_at);
    if low_out.is_err() && result.is_some() {
        let object = read_ptr(memory, u64::from(out_at));
        write_ptr(memory, out, object);
    }
    ctx.shared.borrow_mut().heap.free(block);
    result
}

/// A leaf's built-in class for `progid`.
pub fn class_of_progid(progid: &str) -> Option<[u8; 16]> {
    dlls().iter().find_map(|leaf| leaf.class_of_progid(progid))
}

/// A leaf's activation factory for the Windows Runtime class `class`, the
/// IID and out pointer whole ([`staged`]).
pub fn activation_factory(ctx: &ApiContext, memory: &mut dyn GuestMemory, class: &str, iid: u64, out: u64) -> Option<u64> {
    staged(ctx, memory, iid, out, |memory, iid, out| dlls().iter().find_map(|leaf| leaf.activation_factory(ctx, memory, class, iid, out)))
}

/// A leaf's window procedure `proc_name`, for a message.
pub fn window_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, proc_name: &str, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> Option<u32> {
    dlls().iter().find_map(|leaf| leaf.window_proc(ctx, memory, proc_name, hwnd, msg, wparam, lparam))
}

/// WM_COMMAND to a leaf's dialog, by the leaf whose it is.
pub fn dialog_command(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, id: u32, code: u32) -> bool {
    dlls().iter().any(|leaf| leaf.dialog_command(ctx, memory, dialog, id, code))
}

/// The first leaf's answer at [`Dll::dialog_message`].
pub fn dialog_message(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, msg: u32, wparam: u64, lparam: u64) -> Option<u32> {
    dlls().iter().find_map(|leaf| leaf.dialog_message(ctx, memory, dialog, msg, wparam, lparam))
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

/// The first leaf's answer at [`Dll::wait_due`].
pub fn wait_due(shared: &mut SharedState, thread: u32) -> Option<Option<u64>> {
    dlls().iter().find_map(|leaf| leaf.wait_due(shared, thread))
}

/// Whether any leaf has [`Dll::socket_waits`].
pub fn socket_waits(ctx: &ApiContext) -> bool {
    dlls().iter().any(|leaf| leaf.socket_waits(ctx))
}

/// MessageBeep, by the first leaf that plays it.
pub fn message_beep(ctx: &ApiContext) -> bool {
    dlls().iter().any(|leaf| leaf.message_beep(ctx))
}

/// The first leaf's answer at [`Dll::builtin_is64`].
pub fn builtin_is64(file: &str, command_line: &[u8], directory: &[u8]) -> Option<bool> {
    dlls().iter().find_map(|leaf| leaf.builtin_is64(file, command_line, directory))
}

/// A line shaped by the first leaf that shapes text ([`Dll::shape_line`]).
pub fn shape_line(linked: &crate::win32::ttfont::Linked, units: &[u16], how: &crate::win32::lpk::Shaping) -> Option<crate::win32::lpk::Line> {
    dlls().iter().find_map(|leaf| leaf.shape_line(linked, units, how))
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

// Its tests need the leaves registered: they are `otw-vm`'s
// (`leaves::tests`, #405).


pub fn console_intercepts(name: &str) -> bool {
    dlls().iter().any(|leaf| leaf.console_intercepts(name))
}

pub fn console_arg_count(name: &str) -> Option<usize> {
    dlls().iter().find_map(|leaf| leaf.console_arg_count(name))
}

pub fn console_call32(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &crate::kernel::syscall::Args) -> Option<ApiOutcome> {
    dlls().iter().find_map(|leaf| leaf.console_call32(ctx, memory, name, args))
}

pub fn console_call_any(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<ApiOutcome> {
    dlls().iter().find_map(|leaf| leaf.console_call_any(ctx, memory, name, args))
}

pub fn console_has_pending() -> bool {
    dlls().iter().any(|leaf| leaf.console_has_pending())
}

pub fn ucrt_conio_arg_count(name: &str) -> Option<usize> {
    dlls().iter().find_map(|leaf| leaf.ucrt_conio_arg_count(name))
}

pub fn ucrt_conio_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<ApiOutcome> {
    dlls().iter().find_map(|leaf| leaf.ucrt_conio_call(ctx, memory, name, args))
}

pub fn system_program_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str) -> Option<u32> {
    dlls().iter().find_map(|leaf| leaf.system_program_call(ctx, memory, name))
}

pub fn ucrt_arg_count32(name: &str) -> Option<usize> {
    dlls().iter().find_map(|leaf| leaf.ucrt_arg_count32(name))
}

pub fn ucrt_call32(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    dlls().iter().find_map(|leaf| leaf.ucrt_call32(ctx, memory, name, args))
}

pub fn ucrt_arg_count64(name: &str) -> Option<usize> {
    dlls().iter().find_map(|leaf| leaf.ucrt_arg_count64(name))
}

pub fn ucrt_call64(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<ApiOutcome> {
    dlls().iter().find_map(|leaf| leaf.ucrt_call64(ctx, memory, name, args))
}

pub fn msvcrt_arg_count32(name: &str) -> Option<usize> {
    dlls().iter().find_map(|leaf| leaf.msvcrt_arg_count32(name))
}

pub fn msvcrt_call32(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &ImportName, args: &[u32]) -> Option<ApiOutcome> {
    dlls().iter().find_map(|leaf| leaf.msvcrt_call32(ctx, memory, name, args))
}

pub fn msvcrt_arg_count64(name: &str) -> Option<usize> {
    dlls().iter().find_map(|leaf| leaf.msvcrt_arg_count64(name))
}

pub fn msvcrt_call64(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<ApiOutcome> {
    dlls().iter().find_map(|leaf| leaf.msvcrt_call64(ctx, memory, name, args))
}

pub fn ntdll_crt_serves32(dll: &str, name: &str) -> bool {
    dlls().iter().any(|leaf| leaf.ntdll_crt_serves32(dll, name))
}

pub fn ntdll_crt_arg_count32(name: &str) -> Option<usize> {
    dlls().iter().find_map(|leaf| leaf.ntdll_crt_arg_count32(name))
}

pub fn ntdll_crt_call32(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    dlls().iter().find_map(|leaf| leaf.ntdll_crt_call32(ctx, memory, name, args))
}

pub fn ntdll_crt_serves64(dll: &str, name: &str) -> bool {
    dlls().iter().any(|leaf| leaf.ntdll_crt_serves64(dll, name))
}

pub fn ntdll_crt_only_x86(dll: &str, name: &str) -> bool {
    dlls().iter().any(|leaf| leaf.ntdll_crt_only_x86(dll, name))
}

pub fn ntdll_crt_arg_count64(name: &str) -> Option<usize> {
    dlls().iter().find_map(|leaf| leaf.ntdll_crt_arg_count64(name))
}

pub fn ntdll_crt_call64(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<ApiOutcome> {
    dlls().iter().find_map(|leaf| leaf.ntdll_crt_call64(ctx, memory, name, args))
}

pub fn msvcrt20_arg_count(name: &str) -> Option<usize> {
    dlls().iter().find_map(|leaf| leaf.msvcrt20_arg_count(name))
}

pub fn msvcrt20_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &ImportName, args: &[u32]) -> Option<ApiOutcome> {
    dlls().iter().find_map(|leaf| leaf.msvcrt20_call(ctx, memory, name, args))
}
