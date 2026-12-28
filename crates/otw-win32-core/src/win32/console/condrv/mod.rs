//! The console driver's device, `\Device\ConDrv` (#2307): what a console
//! host that is a program of its own serves a console through. VS Code's
//! terminal brings one: node-pty's `conpty.dll` opens `\Device\ConDrv\Server`
//! and `\Reference` under it, starts `OpenConsole.exe --headless --signal H
//! --server H` (Windows Terminal's console host) with the server handle,
//! and starts the shell with PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE naming its
//! own record of the three handles, the reference among them.
//!
//! The server is a console of OTW's own, a pseudoconsole (`pseudo`) whose
//! terminal is the host program instead of two pipes. The programs in it
//! make their console calls on OTW's console, as in any other; OTW is the
//! one client the host sees (`client`):
//! - it connects when the console's first program starts and disconnects
//!   when its last one is gone; with no reference left either the host's
//!   next read fails (STATUS_PIPE_DISCONNECTED), which ends the host;
//! - what the pseudoconsole would write into its output pipe it writes to
//!   the host as console text, which the host shows on its terminal;
//! - it always has one read of input records under way; what the host
//!   reads from its terminal (keys, a new size, the focus) is typed into
//!   the console.
//!
//! The host reads each request with IOCTL_CONDRV_READ_IO (which also
//! takes the answer to the one before), reads what came with it with
//! IOCTL_CONDRV_READ_INPUT, writes what is to go back with
//! IOCTL_CONDRV_WRITE_OUTPUT and answers with IOCTL_CONDRV_COMPLETE_IO; a
//! read with no request waiting waits off the CPU. The host ending (its
//! server handle gone) closes the console: the programs in it are told,
//! as ClosePseudoConsole tells them.
//!
//! Not served: client handles opened by name under a server or reference
//! (`\Input`, `\Output`, `\Connect`), the requests a client makes itself
//! (IOCTL_CONDRV_ISSUE_USER_IO and the rest: OTW's programs call OTW's
//! console), and the display requests of a console on the kernel's own
//! screen.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

mod client;
pub mod wire;

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use super::pseudo;
use crate::win32::kobj::{self, Object};
use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

pub(super) use client::{begin, modes, process_ended, settle, write};

/// What a handle to the device is (`kobj`'s `Object::Leaf` of this kind).
const LEAF: &str = "condrv";
const DEVICE: &str = "\\Device\\ConDrv\\";

const STATUS_INVALID_DEVICE_REQUEST: u32 = 0xC000_0010;
const STATUS_BUFFER_TOO_SMALL: u32 = 0xC000_0023;
const STATUS_OBJECT_TYPE_MISMATCH: u32 = 0xC000_0024;
const STATUS_PIPE_DISCONNECTED: u32 = 0xC000_00B0;
const STATUS_CANCELLED: u32 = 0xC000_0120;
const STATUS_INVALID_DEVICE_STATE: u32 = 0xC000_0184;
const STATUS_INVALID_BUFFER_SIZE: u32 = 0xC000_0206;
const STATUS_NOT_FOUND: u32 = 0xC000_0225;

/// A handle's object: the server of a console, or a reference to it (what
/// a program is started with to be in that console).
#[derive(Debug)]
pub struct Node {
    pub console: u32,
    pub server: bool,
}

/// What a request is for, to its client (OTW).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum What {
    /// The console's first program: the group it is in.
    Connect(u32),
    Disconnect,
    /// Text for the terminal, of so many bytes.
    Text(usize),
    Mode,
    /// The window's size.
    Window,
    /// Input records.
    Input,
}

/// Which of the client's objects a request names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Names {
    Nothing,
    Input,
    Output,
}

/// A request to the server.
#[derive(Clone, Debug)]
pub(super) struct Request {
    pub id: u64,
    pub what: What,
    pub names: Names,
    /// What the client sends, and what it is to get (as long as it has
    /// room for).
    pub input: Vec<u8>,
    pub output: Vec<u8>,
}

/// How far a console's one client is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stage {
    /// No program yet.
    Idle,
    /// Asked to connect (the requests after it wait in the queue, which
    /// the server reads in order).
    Connecting,
    Connected(wire::Connection),
    /// Refused, or disconnected.
    Over,
}

/// A console served through the device.
#[derive(Debug)]
pub(super) struct Driver {
    server: Weak<Node>,
    /// The references opened to it (those with a handle left count).
    references: Vec<Weak<Node>>,
    /// The process that reads the requests.
    pub host: Option<u32>,
    pub stage: Stage,
    /// The server told its window's size: the console's programs start.
    pub ready: bool,
    /// The console's last program is gone: nothing more is asked.
    pub left: bool,
    /// How many programs have started in it.
    pub started: u64,
    next: u64,
    /// Not yet read by the server, and read but not answered.
    pub queue: VecDeque<Request>,
    pub read: Vec<Request>,
    /// The bytes of text not yet answered.
    pub backlog: usize,
    /// The input mode the server was told.
    pub mode: Option<u32>,
    /// CD_IO_SERVER_INFORMATION's event (the server sets it itself while
    /// its input has records; OTW's console keeps its own input).
    pub input_event: Option<u64>,
}

impl Driver {
    pub fn ask(&mut self, what: What, names: Names, input: Vec<u8>, output: usize) {
        self.next += 1;
        self.queue.push_back(Request { id: self.next, what, names, input, output: vec![0; output] });
    }
}

/// How many consoles are served (so that a call can tell at once there
/// are none).
static SERVED: AtomicUsize = AtomicUsize::new(0);

fn drivers() -> MutexGuard<'static, BTreeMap<u32, Driver>> {
    static DRIVERS: Mutex<BTreeMap<u32, Driver>> = Mutex::new(BTreeMap::new());
    DRIVERS.lock().unwrap_or_else(|p| p.into_inner())
}

/// Work on console `console`'s driver, if it is served. (The consoles'
/// own lock is never taken inside.)
pub(super) fn with<R>(console: u32, f: impl FnOnce(&mut Driver) -> R) -> Option<R> {
    if SERVED.load(Ordering::Relaxed) == 0 {
        return None;
    }
    drivers().get_mut(&console).map(f)
}

/// The served consoles whose server has no handle left.
pub(super) fn dead() -> Vec<u32> {
    if SERVED.load(Ordering::Relaxed) == 0 {
        return Vec::new();
    }
    drivers().iter().filter(|(_, d)| d.server.strong_count() == 0).map(|(&id, _)| id).collect()
}

/// Console `console` is served no more.
fn forget(console: u32) {
    if drivers().remove(&console).is_some() {
        SERVED.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The served consoles.
pub(super) fn served() -> Vec<u32> {
    if SERVED.load(Ordering::Relaxed) == 0 {
        return Vec::new();
    }
    drivers().keys().copied().collect()
}

fn pid(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow().pid
}

/// The device's object `handle` of this process is.
fn node(ctx: &ApiContext, handle: u32) -> Option<Arc<Node>> {
    if SERVED.load(Ordering::Relaxed) == 0 {
        return None;
    }
    let me = pid(ctx);
    let object = kobj::with(|k| match k.get(me, handle) {
        Some(Object::Leaf { kind, object }) if *kind == LEAF => Some(object.clone()),
        _ => None,
    })?;
    object.downcast::<Node>().ok()
}

/// Whether `handle` of this process is a handle to the device.
pub fn serves(ctx: &ApiContext, handle: u32) -> bool {
    node(ctx, handle).is_some()
}

/// A name relative to `root` in OBJECT_ATTRIBUTES, when `root` is a
/// handle to a server or a reference: the name to open (`open`), a
/// reference's marked with a colon.
pub fn rooted(ctx: &ApiContext, root: u32, name: &str) -> Option<String> {
    let node = node(ctx, root)?;
    Some(format!("{DEVICE}{}{}{name}", node.console, if node.server { "" } else { ":" }))
}

/// NtCreateFile or NtOpenFile of `native` with OBJECT_ATTRIBUTES at
/// `attributes`: `\Device\ConDrv\Server` is a new console's server, and
/// `\Reference` under a server or a reference (`rooted`) a reference to
/// its console; the handle, inheritable with OBJ_INHERIT. None: not one
/// of these names.
pub fn open(ctx: &ApiContext, memory: &mut dyn GuestMemory, native: &str, attributes: u64) -> Option<Result<u32, u32>> {
    let rest = native.get(..DEVICE.len()).filter(|start| start.eq_ignore_ascii_case(DEVICE)).map(|_| &native[DEVICE.len()..])?;
    let me = pid(ctx);
    let node = if rest.eq_ignore_ascii_case("Server") {
        let console = super::with(|s| {
            let id = s.create("");
            let c = s.consoles.get_mut(&id).expect("new console");
            pseudo::made(c, (super::DEFAULT_COLUMNS, super::DEFAULT_LINES), me, (0, 0), None);
            id
        });
        let node = Arc::new(Node { console, server: true });
        let driver = Driver { server: Arc::downgrade(&node), references: Vec::new(), host: None, stage: Stage::Idle, ready: false, left: false, started: 0, next: 0, queue: VecDeque::new(), read: Vec::new(), backlog: 0, mode: None, input_event: None };
        drivers().insert(console, driver);
        SERVED.fetch_add(1, Ordering::SeqCst);
        node
    } else {
        // (A name under a handle, as `rooted` wrote it; the driver's other
        // names are as they were: not there.)
        let (root, name) = rest.split_once('\\')?;
        let (console, server) = match root.strip_suffix(':') {
            Some(console) => (console.parse::<u32>().ok()?, false),
            None => (root.parse::<u32>().ok()?, true),
        };
        if !name.eq_ignore_ascii_case("Reference") || with(console, |_| ()).is_none() {
            return Some(Err(STATUS_NOT_FOUND));
        }
        if !server {
            return Some(Err(STATUS_OBJECT_TYPE_MISMATCH));
        }
        let node = Arc::new(Node { console, server: false });
        with(console, |d| {
            d.references.retain(|r| r.strong_count() > 0);
            d.references.push(Arc::downgrade(&node));
        });
        node
    };
    let inherit = memory.read_u32_at(attributes + if memory.ptr_size() == 8 { 0x18 } else { 0xC }).unwrap_or(0) & 2 != 0;
    let handle = kobj::with(|k| {
        let handle = k.create(me, Object::Leaf { kind: LEAF, object: node })?;
        k.set_inheritable(me, handle, inherit);
        Some(handle)
    });
    // (The server's console with no handle to it goes as any whose server
    // closed: `client::process_ended`.)
    Some(handle.ok_or(0xC000_009A)) // STATUS_INSUFFICIENT_RESOURCES
}

/// PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE's value when it is not a
/// pseudoconsole CreatePseudoConsole made but the address of a record of
/// three handles (a signal pipe, a reference, the host's process), as
/// `conpty.dll` keeps (the published `winconpty.h`) and CreateProcess
/// reads: the pseudoconsole its reference is to.
pub fn hpcon(ctx: &ApiContext, memory: &mut dyn GuestMemory, value: u64) -> Option<u64> {
    if SERVED.load(Ordering::Relaxed) == 0 {
        return None;
    }
    let reference = memory.read_ptr_at(value + u64::from(memory.ptr_size()))?;
    let node = node(ctx, crate::win32::no_handle::narrow(reference)?)?;
    Some(0x7C00_0000 | u64::from(node.console))
}

/// What a request made of the device came to.
enum Answer {
    /// Its status, and how many bytes it gave.
    Done(u32, u64),
    /// It waits off the CPU: the call is made again.
    Again,
}

/// DeviceIoControl, NtDeviceIoControlFile and GetFileType of a handle to
/// the device; `None`: another handle, or another call.
pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    if SERVED.load(Ordering::Relaxed) == 0 || !matches!(name, "DeviceIoControl" | "NtDeviceIoControlFile" | "GetFileType") {
        return None;
    }
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let node = node(ctx, crate::win32::no_handle::narrow(arg(0))?)?;
    match name {
        // (FILE_TYPE_CHAR, a server and a reference alike.)
        "GetFileType" => Some(ApiOutcome::wide(2, 1)),
        // (handle, code, in, its length, out, its length, &returned,
        // OVERLAPPED)
        "DeviceIoControl" => {
            let answer = control(ctx, memory, &node, arg(1) as u32, (arg(2), arg(3) as u32), (arg(4), arg(5) as u32));
            let Answer::Done(status, information) = answer else { return Some(ApiOutcome::wide(0, 8)) };
            if arg(6) != 0 {
                let _ = memory.write_u32_at(arg(6), information as u32);
            }
            if status != 0 {
                ctx.shared.borrow_mut().last_error = crate::win32::nt::dos_error(status);
            }
            Some(ApiOutcome::wide(u64::from(status == 0), 8))
        }
        // (handle, event, routine, context, block, code, in, its length,
        // out, its length)
        "NtDeviceIoControlFile" => {
            let answer = control(ctx, memory, &node, arg(5) as u32, (arg(6), arg(7) as u32), (arg(8), arg(9) as u32));
            let Answer::Done(status, information) = answer else { return Some(ApiOutcome::wide(0, 10)) };
            crate::win32::ntfile::write_io_status(memory, arg(4), status, information);
            Some(ApiOutcome::wide(u64::from(status), 10))
        }
        _ => None,
    }
}

/// A request of the device through `node`. As Windows Server 2025 and
/// 2022 answer (`condrv2307.c`): a reference takes none of them, nor the
/// server one it does not know (STATUS_INVALID_DEVICE_REQUEST); a packet
/// shorter than its structure is STATUS_INVALID_BUFFER_SIZE; one that
/// names a request not read, or answered already, STATUS_CANCELLED; a
/// piece that reaches past the request's input or output is taken as far
/// as that goes, with success; the input event is told once.
fn control(ctx: &ApiContext, memory: &mut dyn GuestMemory, node: &Node, code: u32, (input, input_len): (u64, u32), (output, output_len): (u64, u32)) -> Answer {
    let ptr = memory.ptr_size();
    let console = node.console;
    if super::trace() {
        eprintln!("[condrv] console {console}: request {code:#x}, {input_len} byte(s) in, {output_len} out");
    }
    if !node.server {
        return Answer::Done(STATUS_INVALID_DEVICE_REQUEST, 0);
    }
    match code {
        wire::IOCTL_READ_IO => {
            // The answer to the request before, when it has one.
            if input != 0 && input_len as usize >= wire::Complete::size(ptr) {
                if let Some(complete) = wire::Complete::read(memory, input) {
                    answer(ctx, memory, console, complete);
                }
            }
            read_io(ctx, memory, console, (output, output_len))
        }
        wire::IOCTL_COMPLETE_IO => match wire::Complete::read(memory, input).filter(|_| input_len as usize >= wire::Complete::size(ptr)) {
            Some(complete) if answer(ctx, memory, console, complete) => Answer::Done(0, 0),
            Some(_) => Answer::Done(STATUS_CANCELLED, 0),
            None => Answer::Done(STATUS_INVALID_BUFFER_SIZE, 0),
        },
        wire::IOCTL_READ_INPUT | wire::IOCTL_WRITE_OUTPUT => {
            let Some(operation) = wire::Operation::read(memory, input).filter(|_| input_len as usize >= wire::Operation::size(ptr)) else {
                return Answer::Done(STATUS_INVALID_BUFFER_SIZE, 0);
            };
            let (data, size, offset) = (operation.buffer.data, operation.buffer.size as usize, operation.buffer.offset as usize);
            let found = if code == wire::IOCTL_READ_INPUT {
                let bytes = with(console, |d| d.read.iter().find(|r| r.id == operation.id).map(|r| piece(&r.input, offset, size).to_vec())).flatten();
                bytes.map(|bytes| memory.write_bytes_at(data, &bytes))
            } else {
                let bytes = memory.read_bytes_at(data, size).unwrap_or_default();
                with(console, |d| d.read.iter_mut().find(|r| r.id == operation.id).map(|r| put(&mut r.output, offset, &bytes))).flatten().map(Some)
            };
            Answer::Done(if found.is_some() { 0 } else { STATUS_CANCELLED }, 0)
        }
        wire::IOCTL_SET_SERVER_INFORMATION => {
            let event = memory.read_ptr_at(input).unwrap_or(0);
            let first = with(console, |d| std::mem::replace(&mut d.input_event, Some(event)).is_none()).unwrap_or(false);
            Answer::Done(if first { 0 } else { STATUS_INVALID_DEVICE_STATE }, 0)
        }
        wire::IOCTL_ALLOW_VIA_UIACCESS => Answer::Done(0, 0),
        _ => Answer::Done(STATUS_INVALID_DEVICE_REQUEST, 0),
    }
}

/// The `size` bytes of `bytes` from `offset`, as far as there are any.
fn piece(bytes: &[u8], offset: usize, size: usize) -> &[u8] {
    let start = offset.min(bytes.len());
    &bytes[start..offset.saturating_add(size).min(bytes.len()).max(start)]
}

/// `bytes` into `output` at `offset`, as far as they fit.
fn put(output: &mut [u8], offset: usize, bytes: &[u8]) {
    let start = offset.min(output.len());
    let room = &mut output[start..];
    let fits = bytes.len().min(room.len());
    room[..fits].copy_from_slice(&bytes[..fits]);
}

/// The server's answer to a request it read: what it writes back, then
/// what its client does with it. False for one it did not read.
fn answer(ctx: &ApiContext, memory: &mut dyn GuestMemory, console: u32, complete: wire::Complete) -> bool {
    let written = if complete.write.size == 0 { Some(Vec::new()) } else { memory.read_bytes_at(complete.write.data, complete.write.size as usize) };
    let request = with(console, |d| {
        let at = d.read.iter().position(|r| r.id == complete.id)?;
        let mut request = d.read.remove(at);
        if let Some(written) = &written {
            put(&mut request.output, complete.write.offset as usize, written);
        }
        Some(request)
    })
    .flatten();
    let Some(request) = request else { return false };
    if super::trace() {
        eprintln!("[condrv] console {console}: {:?} ({}) answered {:#x}, {} byte(s)", request.what, request.id, complete.status, complete.information);
    }
    client::answered(ctx, memory, console, request, complete.status, complete.information);
    kobj::notify();
    true
}

/// Whether console `console` has had its programs and has none now, nor
/// one about to start in it, nor a reference with a handle left through
/// which one could: its server's next read is STATUS_PIPE_DISCONNECTED
/// (measured, `condrv2307.c`), which is what ends a host whose terminal
/// let its reference go (node-pty's ConptyReleasePseudoConsole) once the
/// shell is gone. (One that never had a program waits.)
fn deserted(console: u32) -> bool {
    let gone = with(console, |d| d.stage == Stage::Over && d.left && d.queue.is_empty() && !d.references.iter().any(|r| r.strong_count() > 0));
    gone == Some(true) && super::with(|s| s.processes_of(console).is_empty() && !s.starting.values().any(|start| start.pseudo == Some(console)))
}

/// IOCTL_CONDRV_READ_IO's request: the next one's descriptor and, after
/// it, as much of what its client sent as there is room for (a connect's
/// 1340 bytes whole in the 2048 the probe gave); with none, the wait for
/// one. Room for less than a descriptor is STATUS_BUFFER_TOO_SMALL at
/// once, request or not.
fn read_io(ctx: &ApiContext, memory: &mut dyn GuestMemory, console: u32, (output, output_len): (u64, u32)) -> Answer {
    let ptr = memory.ptr_size();
    let me = pid(ctx);
    if (output_len as usize) < wire::Descriptor::size(ptr) {
        return Answer::Done(STATUS_BUFFER_TOO_SMALL, 0);
    }
    loop {
        // (Taken before the look: a request made after it changes it.)
        let since = kobj::generation();
        let next = with(console, |d| {
            d.host = Some(me);
            let (process, input, output) = match (d.stage, d.queue.front()?.what) {
                (_, What::Connect(_)) => (0, 0, 0),
                (Stage::Connected(c), _) => (c.process, c.input, c.output),
                // (Nothing but a connect goes to a server that took none.)
                _ => {
                    d.queue.clear();
                    return None;
                }
            };
            let mut request = d.queue.pop_front()?;
            // (CD_CONNECTION_INFORMATION is as wide as the server's handles.)
            if matches!(request.what, What::Connect(_)) {
                request.output = vec![0; wire::Connection::size(ptr)];
            }
            let (function, process, object) = match (request.what, request.names) {
                // (The client's process and thread.)
                (What::Connect(group), _) => (wire::IO_CONNECT, u64::from(group), 0),
                (What::Disconnect, _) => (wire::IO_DISCONNECT, process, 0),
                (_, Names::Input) => (wire::IO_USER_DEFINED, process, input),
                (_, _) => (wire::IO_USER_DEFINED, process, output),
            };
            let descriptor = wire::Descriptor { id: request.id, process, object, function, input: request.input.len() as u32, output: request.output.len() as u32 };
            let mut bytes = descriptor.bytes(ptr);
            let room = output_len as usize - bytes.len();
            bytes.extend(&request.input[..request.input.len().min(room)]);
            d.read.push(request);
            Some(bytes)
        })
        .flatten();
        if let Some(bytes) = next {
            let _ = memory.write_bytes_at(output, &bytes);
            return Answer::Done(0, bytes.len() as u64);
        }
        if deserted(console) {
            return Answer::Done(STATUS_PIPE_DISCONNECTED, 0);
        }
        match crate::win32::ipc::until_change(ctx, memory, since) {
            Some(true) => return Answer::Again,
            Some(false) => {}
            None => return Answer::Done(STATUS_CANCELLED, 0),
        }
    }
}

#[cfg(test)]
mod tests;
