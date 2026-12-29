//! USER32's raw input (#1612): RegisterRawInputDevices and its kin,
//! WM_INPUT for the mouse and the keyboard, GetRawInputData and
//! GetRawInputBuffer, the device list; the pointer API for a mouse
//! (`pointer`) and touch and gestures on a machine without a digitizer
//! (`gesture`).
//!
//! What a record holds and who gets it is Windows' as Server 2025 and
//! 2022 answered `scripts/windows-oracle/raw1612.c` (32- and 64-bit,
//! runs 51596692433 and 51597695332; `testdata/raw1612-*-windows.txt`).
//! Records are made where the input is made, as Windows' raw input
//! thread makes them before any window message: SendInput's from its
//! INPUTs ([`injected`]), the bare-metal desktop's from its mouse's and
//! keyboard's reports ([`mouse_report`], [`key_report`]: the kernel's
//! two calls, so a mouse's raw deltas are the hardware's even where the
//! pointer stays at the screen's edge). They go to the processes that
//! registered for them (`registry`), each as a WM_INPUT posted to the
//! registration's window.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::{HashMap, VecDeque};

use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt, GuestMessage};

pub mod devices;
pub mod gesture;
pub mod pointer;
pub mod record;
pub mod registry;

#[cfg(test)]
mod high_tests;
#[cfg(test)]
mod tests;

pub use record::{Data, Record};

pub const WM_INPUT_DEVICE_CHANGE: u32 = 0x00FE;
pub const WM_INPUT: u32 = 0x00FF;
/// WM_INPUT_DEVICE_CHANGE's wParam for a device there.
pub const GIDC_ARRIVAL: u32 = 1;

pub const RIM_TYPEMOUSE: u32 = 0;
pub const RIM_TYPEKEYBOARD: u32 = 1;
/// WM_INPUT's wParam (and the header's): the foreground's input, or a
/// background sink's.
pub const RIM_INPUT: u32 = 0;
pub const RIM_INPUTSINK: u32 = 1;

pub const RIDEV_REMOVE: u32 = 0x0001;
/// The two bits of EXCLUDE (0x10), PAGEONLY (0x20) and NOLEGACY (both).
pub const RIDEV_EXCLUDE_MASK: u32 = 0x0030;
pub const RIDEV_EXCLUDE: u32 = 0x0010;
pub const RIDEV_PAGEONLY: u32 = 0x0020;
pub const RIDEV_NOLEGACY: u32 = 0x0030;
pub const RIDEV_INPUTSINK: u32 = 0x0100;
/// CAPTUREMOUSE for the mouse, NOHOTKEYS for the keyboard.
pub const RIDEV_CAPTUREMOUSE: u32 = 0x0200;
pub const RIDEV_APPKEYS: u32 = 0x0400;
pub const RIDEV_EXINPUTSINK: u32 = 0x1000;
pub const RIDEV_DEVNOTIFY: u32 = 0x2000;
const RIDEV_VALID: u32 = RIDEV_REMOVE | RIDEV_EXCLUDE_MASK | RIDEV_INPUTSINK | RIDEV_CAPTUREMOUSE | RIDEV_APPKEYS | RIDEV_EXINPUTSINK | RIDEV_DEVNOTIFY;

/// GetRawInputData's commands.
pub const RID_INPUT: u32 = 0x1000_0003;
pub const RID_HEADER: u32 = 0x1000_0005;

const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const ERROR_NOACCESS: u32 = 998;
const ERROR_INVALID_FLAGS: u32 = 1004;

/// The most records a process keeps that it has not let go.
const KEPT: usize = 1024;

/// A process's raw input: the records its WM_INPUT messages name, the
/// one each thread took last (GetRawInputData reads it until the thread
/// takes the next: run 51597695332), its pointer state and gestures.
#[derive(Debug, Default)]
pub struct State {
    records: VecDeque<(u32, Record)>,
    next: u32,
    taken: HashMap<u32, u32>,
    pub pointer: pointer::State,
    pub gestures: gesture::State,
}

impl State {
    /// A handle for `record` (WM_INPUT's lParam, an HRAWINPUT).
    fn keep(&mut self, record: Record) -> u32 {
        self.next = self.next.wrapping_add(1) & 0x3_FFFF;
        let handle = 0x0090_0000 | (self.next << 2);
        if self.records.len() >= KEPT {
            self.records.pop_front();
        }
        self.records.push_back((handle, record));
        handle
    }

    fn record(&self, handle: u32) -> Option<Record> {
        self.records.iter().find(|r| r.0 == handle).map(|r| r.1)
    }

    fn forget(&mut self, handle: u32) {
        self.records.retain(|r| r.0 != handle);
    }
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "RegisterRawInputDevices" | "GetRegisteredRawInputDevices" | "GetRawInputDeviceList" | "GetRawInputBuffer" | "DefRawInputProc" => 3,
        "GetRawInputDeviceInfoA" | "GetRawInputDeviceInfoW" => 4,
        "GetRawInputData" => 5,
        _ => return pointer::arg_count(name).or_else(|| gesture::arg_count(name)),
    })
}

fn fail(ctx: &ApiContext, code: u32) -> u32 {
    ctx.shared.borrow_mut().last_error = code;
    0
}

/// -1 (a UINT's failure) with `code`.
fn minus_one(ctx: &ApiContext, code: u32) -> u32 {
    ctx.shared.borrow_mut().last_error = code;
    u32::MAX
}

/// A 32-bit process on (OTW's answer of) a 64-bit Windows.
fn wow64(ctx: &ApiContext) -> bool {
    let shared = ctx.shared.borrow();
    !shared.x64 && shared.needs_nt
}

fn header_size(memory: &dyn GuestMemory) -> u32 {
    if memory.ptr_size() == 8 { 24 } else { 16 }
}

fn read_ptr(memory: &mut dyn GuestMemory, va: u64) -> u32 {
    memory.read_ptr_at(va).unwrap_or(0) as u32
}

fn write_ptr(memory: &mut dyn GuestMemory, va: u64, value: u32) {
    let _ = memory.write_ptr_at(va, u64::from(value));
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32], count: usize) -> Option<ApiOutcome> {
    if pointer::arg_count(name).is_some() {
        return pointer::dispatch(ctx, memory, name, args, count);
    }
    if gesture::arg_count(name).is_some() {
        return gesture::dispatch(ctx, memory, name, args, count);
    }
    let a = |i: usize| args.get(i).copied().unwrap_or(0);
    // (Pointers whole: a 64-bit program's may be above 4 GiB, #2246.)
    let at = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    let value = match name {
        "RegisterRawInputDevices" => register(ctx, memory, at(0), a(1), a(2)),
        "GetRegisteredRawInputDevices" => registered(ctx, memory, at(0), at(1), a(2)),
        "GetRawInputDeviceList" => device_list(ctx, memory, at(0), at(1), a(2)),
        "GetRawInputDeviceInfoA" | "GetRawInputDeviceInfoW" => device_info(ctx, memory, a(0), a(1), at(2), at(3), name.ends_with('W')),
        "GetRawInputData" => data(ctx, memory, a(0), a(1), at(2), at(3), a(4)),
        "GetRawInputBuffer" => buffer(ctx, memory, at(0), at(1), a(2)),
        // (inputs, count, header size): nothing to do with what the
        // window procedure left; -1 for a header size not the process's
        // RAWINPUTHEADER's, with no error set.
        "DefRawInputProc" => return Some(ApiOutcome::signed(if a(2) == header_size(memory) { 0 } else { -1 }, count)),
        _ => return None,
    };
    Some(ApiOutcome::new(value, count))
}

/// RegisterRawInputDevices(devices, count, size): each RAWINPUTDEVICE
/// (usUsagePage, usUsage, dwFlags, hwndTarget) checked as Windows checks
/// it, then all taken. A usage registered again has its new flags and
/// window; RIDEV_REMOVE takes it back (none to take back is no error).
/// RIDEV_DEVNOTIFY: the window gets WM_INPUT_DEVICE_CHANGE (GIDC_ARRIVAL)
/// for each device of the usage there is, and the flag is not kept
/// (GetRegisteredRawInputDevices does not give it back).
fn register(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u64, count: u32, size: u32) -> u32 {
    let x64 = memory.ptr_size() == 8;
    // (No devices: FALSE with the error left as it was.)
    if at == 0 || count == 0 {
        return 0;
    }
    if size != if x64 { 16 } else { 12 } {
        return fail(ctx, ERROR_INVALID_PARAMETER);
    }
    let pid = ctx.shared.borrow().pid;
    let mut taken = Vec::new();
    for i in 0..count.min(64) {
        let va = at + u64::from(i * size);
        let pair = memory.read_u32_at(va).unwrap_or(0);
        let (page, usage) = (pair as u16, (pair >> 16) as u16);
        let flags = memory.read_u32_at(va + 4).unwrap_or(0);
        let hwnd = read_ptr(memory, va + 8);
        let mode = flags & RIDEV_EXCLUDE_MASK;
        let mouse = page == 1 && usage == 2;
        let error = if flags & !RIDEV_VALID != 0 || (mouse && flags & RIDEV_CAPTUREMOUSE != 0 && mode != RIDEV_NOLEGACY) {
            Some(ERROR_INVALID_FLAGS)
        } else if (flags & RIDEV_REMOVE != 0 && hwnd != 0)
            || (flags & (RIDEV_INPUTSINK | RIDEV_EXINPUTSINK) != 0 && hwnd == 0)
            || (mode == RIDEV_PAGEONLY && usage != 0)
            || (mode == RIDEV_NOLEGACY && !(page == 1 && (usage == 2 || usage == 6)))
            || (hwnd != 0 && !crate::win32::user::is_window(ctx, hwnd))
        {
            Some(ERROR_INVALID_PARAMETER)
        } else {
            None
        };
        if let Some(code) = error {
            return fail(ctx, code);
        }
        taken.push(registry::Registration { pid, page, usage, flags, hwnd });
    }
    for g in taken {
        let remove = g.flags & RIDEV_REMOVE != 0;
        registry::set(registry::Registration { flags: g.flags & !(RIDEV_REMOVE | RIDEV_DEVNOTIFY), ..g }, remove);
        if !remove && g.flags & RIDEV_DEVNOTIFY != 0 && g.hwnd != 0 && g.page == 1 {
            for (device, kind) in devices::DEVICES {
                let usage = if kind == RIM_TYPEMOUSE { 2 } else { 6 };
                if g.usage == usage || (g.usage == 0 && g.flags & RIDEV_EXCLUDE_MASK == RIDEV_PAGEONLY) {
                    crate::win32::user::post(ctx, g.hwnd, WM_INPUT_DEVICE_CHANGE, GIDC_ARRIVAL, device);
                }
            }
        }
    }
    1
}

/// GetRegisteredRawInputDevices(devices, &count, size): the process's
/// registrations; with no buffer 0 and their number; a buffer too small
/// -1, ERROR_INSUFFICIENT_BUFFER and their number.
fn registered(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u64, count_at: u64, size: u32) -> u32 {
    let x64 = memory.ptr_size() == 8;
    if size != if x64 { 16 } else { 12 } {
        return minus_one(ctx, ERROR_INVALID_PARAMETER);
    }
    if count_at == 0 {
        return minus_one(ctx, ERROR_NOACCESS);
    }
    let regs = registry::registered(ctx.shared.borrow().pid);
    let n = regs.len() as u32;
    if at == 0 {
        let _ = memory.write_u32_at(count_at, n);
        return 0;
    }
    if memory.read_u32_at(count_at).unwrap_or(0) < n {
        let _ = memory.write_u32_at(count_at, n);
        return minus_one(ctx, ERROR_INSUFFICIENT_BUFFER);
    }
    for (i, g) in regs.iter().enumerate() {
        let va = at + i as u64 * u64::from(size);
        let _ = memory.write_u32_at(va, u32::from(g.page) | u32::from(g.usage) << 16);
        let _ = memory.write_u32_at(va + 4, g.flags);
        write_ptr(memory, va + 8, g.hwnd);
    }
    n
}

/// GetRawInputDeviceList(list, &count, size): the mouse and the keyboard
/// (RAWINPUTDEVICELIST: hDevice, dwType).
fn device_list(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u64, count_at: u64, size: u32) -> u32 {
    let x64 = memory.ptr_size() == 8;
    if size != if x64 { 16 } else { 8 } {
        return minus_one(ctx, ERROR_INVALID_PARAMETER);
    }
    if count_at == 0 {
        return minus_one(ctx, ERROR_NOACCESS);
    }
    let n = devices::DEVICES.len() as u32;
    if at == 0 {
        let _ = memory.write_u32_at(count_at, n);
        return 0;
    }
    if memory.read_u32_at(count_at).unwrap_or(0) < n {
        let _ = memory.write_u32_at(count_at, n);
        return minus_one(ctx, ERROR_INSUFFICIENT_BUFFER);
    }
    for (i, (handle, kind)) in devices::DEVICES.iter().enumerate() {
        let va = at + i as u64 * u64::from(size);
        write_ptr(memory, va, *handle);
        let _ = memory.write_u32_at(va + if x64 { 8 } else { 4 }, *kind);
        if x64 {
            let _ = memory.write_u32_at(va + 12, 0);
        }
    }
    n
}

/// GetRawInputDeviceInfoA/W(device, command, data, &size).
fn device_info(ctx: &ApiContext, memory: &mut dyn GuestMemory, device: u32, command: u32, at: u64, size_at: u64, wide: bool) -> u32 {
    if devices::type_of(device).is_none() {
        return minus_one(ctx, ERROR_INVALID_HANDLE);
    }
    if size_at == 0 {
        return minus_one(ctx, ERROR_NOACCESS);
    }
    let size = memory.read_u32_at(size_at).unwrap_or(0);
    match command {
        devices::RIDI_DEVICENAME => {
            let units = devices::name_units(device);
            if at == 0 {
                let _ = memory.write_u32_at(size_at, if wide { units } else { units * 2 });
                return 0;
            }
            if size < units {
                let _ = memory.write_u32_at(size_at, if wide { units } else { units * 2 });
                return minus_one(ctx, ERROR_INSUFFICIENT_BUFFER);
            }
            let name = devices::name(device);
            if wide {
                let mut bytes: Vec<u8> = name.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
                bytes.extend_from_slice(&[0; 4]);
                let _ = memory.write_bytes_at(at, &bytes);
            } else {
                let mut bytes = name.as_bytes().to_vec();
                bytes.extend_from_slice(&[0; 2]);
                let _ = memory.write_bytes_at(at, &bytes);
            }
            units
        }
        devices::RIDI_DEVICEINFO => {
            // (cbSize is not looked at: 0 is answered as 32 is.)
            if at == 0 {
                let _ = memory.write_u32_at(size_at, 32);
                return 0;
            }
            if size < 32 {
                let _ = memory.write_u32_at(size_at, 32);
                return minus_one(ctx, ERROR_INSUFFICIENT_BUFFER);
            }
            let _ = memory.write_bytes_at(at, &devices::info(device));
            32
        }
        // A mouse and a keyboard have no HID preparsed data.
        devices::RIDI_PREPARSEDDATA => {
            let _ = memory.write_u32_at(size_at, 0);
            0
        }
        _ => minus_one(ctx, ERROR_INVALID_PARAMETER),
    }
}

/// GetRawInputData(input, command, data, &size, header size): the record
/// (RID_INPUT) or its header (RID_HEADER) in the process's layout. A
/// buffer too small: -1, ERROR_INSUFFICIENT_BUFFER and the size, in a
/// WOW64 process the record's 64-bit size (48 for the mouse's 40, 40 for
/// the keyboard's 32), as Windows answers it.
fn data(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, command: u32, at: u64, size_at: u64, header: u32) -> u32 {
    let x64 = memory.ptr_size() == 8;
    if header != header_size(memory) {
        return minus_one(ctx, ERROR_INVALID_PARAMETER);
    }
    let Some(record) = ctx.shared.borrow().rawinput.record(handle) else {
        return minus_one(ctx, ERROR_INVALID_HANDLE);
    };
    let bytes = match command {
        RID_INPUT => record.bytes(x64),
        RID_HEADER => record.header_bytes(x64),
        _ => return minus_one(ctx, ERROR_INVALID_PARAMETER),
    };
    if size_at == 0 {
        return minus_one(ctx, ERROR_NOACCESS);
    }
    let len = bytes.len() as u32;
    if at == 0 {
        let _ = memory.write_u32_at(size_at, len);
        return 0;
    }
    if memory.read_u32_at(size_at).unwrap_or(0) < len {
        let needed = if command == RID_INPUT && wow64(ctx) { record.size(24) } else { len };
        let _ = memory.write_u32_at(size_at, needed);
        return minus_one(ctx, ERROR_INSUFFICIENT_BUFFER);
    }
    let _ = memory.write_bytes_at(at, &bytes);
    len
}

/// The WM_INPUT messages waiting for this thread: (index in the posted
/// queue, handle).
fn queued_inputs(ctx: &ApiContext, thread: u32) -> Vec<(usize, u32)> {
    let shared = ctx.shared.borrow();
    let gui = &shared.gui;
    gui.posted
        .iter()
        .enumerate()
        .filter(|(_, m)| m.message == WM_INPUT && crate::win32::user::owned_by(gui, m.hwnd, thread))
        .map(|(i, m)| (i, m.lparam))
        .collect()
}

/// GetRawInputBuffer(data, &size, header size): the records waiting for
/// the thread, taken with their WM_INPUT messages, as many as fit, each
/// at the next 8-byte boundary (a 32-bit process's 4). A 64-bit process
/// and a 32-bit one under WOW64 get them with 64-bit headers (24 bytes:
/// the mouse's 48, the keyboard's 40), as Windows writes them for both;
/// only a 32-bit Windows' 32-bit ones. With no buffer: 0 and the first
/// record's size; one too small for it: -1, ERROR_INSUFFICIENT_BUFFER and
/// that size; none waiting: 0 and a size of 0.
fn buffer(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u64, size_at: u64, header: u32) -> u32 {
    let x64 = memory.ptr_size() == 8;
    if header != header_size(memory) {
        return minus_one(ctx, ERROR_INVALID_PARAMETER);
    }
    if size_at == 0 {
        return minus_one(ctx, ERROR_NOACCESS);
    }
    let wide = x64 || wow64(ctx);
    let align = if wide { 8 } else { 4 };
    let thread = memory.current_thread();
    let queued: Vec<(usize, u32, Record)> = {
        let waiting = queued_inputs(ctx, thread);
        let shared = ctx.shared.borrow();
        waiting.into_iter().filter_map(|(i, h)| shared.rawinput.record(h).map(|r| (i, h, r))).collect()
    };
    let Some(first) = queued.first().map(|q| q.2.size(if wide { 24 } else { 16 })) else {
        let _ = memory.write_u32_at(size_at, 0);
        return 0;
    };
    if at == 0 {
        let _ = memory.write_u32_at(size_at, first);
        return 0;
    }
    let room = memory.read_u32_at(size_at).unwrap_or(0);
    if room < first {
        let _ = memory.write_u32_at(size_at, first);
        return minus_one(ctx, ERROR_INSUFFICIENT_BUFFER);
    }
    let mut offset = 0u32;
    let mut written = Vec::new();
    for &(index, handle, record) in &queued {
        let bytes = record.bytes(wide);
        if offset + bytes.len() as u32 > room {
            break;
        }
        let _ = memory.write_bytes_at(at + u64::from(offset), &bytes);
        offset = (offset + bytes.len() as u32).div_ceil(align) * align;
        written.push((index, handle));
    }
    let mut shared = ctx.shared.borrow_mut();
    for &(index, handle) in written.iter().rev() {
        shared.gui.posted.remove(index);
        shared.rawinput.forget(handle);
    }
    written.len() as u32
}

/// The records delivered to this process since it last looked, each a
/// WM_INPUT posted to its registration's window (none: the window with
/// the keyboard focus, else the active one; a window gone: nothing).
pub fn take_delivered(ctx: &ApiContext) {
    let pid = ctx.shared.borrow().pid;
    let mail = registry::take_mail(pid);
    if mail.is_empty() {
        return;
    }
    let mut shared = ctx.shared.borrow_mut();
    for (hwnd, record) in mail {
        let target = match hwnd {
            0 if shared.gui.focus_hwnd != 0 => shared.gui.focus_hwnd,
            0 => shared.gui.active_hwnd,
            hwnd => hwnd,
        };
        if target == 0 || shared.gui.window(target).is_none() {
            continue;
        }
        let handle = shared.rawinput.keep(record);
        shared.gui.posted.push_back(GuestMessage { hwnd: target, message: WM_INPUT, wparam: record.wparam, lparam: handle });
    }
    drop(shared);
    crate::win32::sync::wake_key(ctx, crate::win32::kobj::KEY_MESSAGES);
}

/// Whether a message taken off the queue may be raw input's or a
/// pointer's (the one look for a process that has neither).
pub fn watching(ctx: &ApiContext) -> bool {
    let shared = ctx.shared.borrow();
    !shared.rawinput.records.is_empty() || shared.rawinput.pointer.mouse_in_pointer == Some(true)
}

/// `thread` took `message` off its queue: a WM_INPUT's record is the one
/// GetRawInputData reads from now on, the one it took before goes; a
/// pointer message's frame is GetPointerInfo's.
pub fn taken(ctx: &ApiContext, thread: u32, message: &GuestMessage) {
    if message.message == WM_INPUT {
        let mut shared = ctx.shared.borrow_mut();
        let state = &mut shared.rawinput;
        if let Some(before) = state.taken.insert(thread, message.lparam) {
            if before != message.lparam {
                state.forget(before);
            }
        }
        return;
    }
    pointer::taken(ctx, thread, message);
}

/// SendInput's records (Windows': one per INPUT, its data as given, no
/// device): a MOUSEINPUT's moves, buttons and wheel; a KEYBDINPUT's key
/// with its scan code as given (KEYEVENTF_UNICODE makes none).
pub fn injected(ctx: &ApiContext, inputs: &[(crate::win32::inputhook::Injected, u32, u64)]) {
    if !registry::any() {
        return;
    }
    use crate::win32::inputhook::Injected;
    let (pid, records) = {
        let shared = ctx.shared.borrow();
        let gui = &shared.gui;
        let mut alt = gui.async_keys[0x12] & 0x80 != 0;
        let mut records = Vec::new();
        for &(input, _, extra) in inputs {
            match input {
                Injected::Mouse { dx, dy, data, flags } => records.extend(record::from_mouse_input(dx, dy, data, flags, extra)),
                Injected::Key { flags, .. } if flags & 4 != 0 => {}
                Injected::Key { vk, scan, flags } => {
                    let (event, (scan, _)) = crate::win32::inputhook::injected_key(gui, vk, scan, flags);
                    let crate::win32::RawInput::Key { vk, down, .. } = event else { continue };
                    let generic = crate::win32::keystate::generic(vk & 0xFF);
                    if generic == 0x12 {
                        alt = down;
                    }
                    let message = key_message(down, alt || generic == 0x12 || generic == 0x79);
                    // (RI_KEY_E0 is KEYEVENTF_EXTENDEDKEY: the right Shift
                    // a hook sees extended is not, nor VK_RCONTROL alone.)
                    records.push(record::from_key(scan, flags & 1 != 0, !down, vk, message, extra, 0));
                }
            }
        }
        (shared.pid, records)
    };
    for record in records {
        registry::deliver(pid, record);
    }
}

/// WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN or WM_SYSKEYUP.
fn key_message(down: bool, sys: bool) -> u32 {
    match (down, sys) {
        (true, false) => 0x0100,
        (false, false) => 0x0101,
        (true, true) => 0x0104,
        (false, true) => 0x0105,
    }
}

/// The kernel's hook for each report of its mouse (the bare-metal
/// desktop's, before the pointer is placed or anyone has the input): a
/// relative report's motion as the hardware gave it (Err), a tablet's
/// point (Ok) as MOUSE_MOVE_ABSOLUTE in 0..65535 across the screen
/// `screen`; `changed` buttons (bit 0 left, 1 right, 2 middle) now as in
/// `now`; the wheel's and the pan's notches.
pub fn mouse_report(motion: Result<(i32, i32), (i32, i32)>, screen: (i32, i32), changed: u8, now: u8, wheel: i32, pan: i32) {
    if !registry::any() {
        return;
    }
    let (delta, absolute) = match motion {
        Err(by) => (by, false),
        Ok((x, y)) => {
            let scale = |v: i32, extent: i32| (i64::from(v) * 65535 / i64::from((extent - 1).max(1))) as i32;
            ((scale(x, screen.0), scale(y, screen.1)), true)
        }
    };
    for mut record in record::from_mouse_report(devices::MOUSE, delta, changed, now, wheel, pan) {
        if let Data::Mouse { flags, x, y, .. } = &mut record.data {
            if absolute {
                *flags = record::MOUSE_MOVE_ABSOLUTE;
                (*x, *y) = delta;
            }
        }
        registry::deliver(0, record);
    }
}

/// Alt as the keyboard's reports left it (WM_SYSKEYDOWN in a record).
static ALT: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// The kernel's hook for each key of its keyboard (`scan`, of the
/// extended set or not, pressed or released; `vk` the key's in the
/// layout, its left or right side): its record, the keyboard device's.
pub fn key_report(scan: u8, extended: bool, released: bool, vk: Option<u32>) {
    if !registry::any() {
        return;
    }
    let vk = vk.unwrap_or(0xFF);
    let generic = crate::win32::keystate::generic(vk & 0xFF);
    if generic == 0x12 {
        ALT.store(!released, core::sync::atomic::Ordering::Relaxed);
    }
    let alt = ALT.load(core::sync::atomic::Ordering::Relaxed);
    let message = key_message(!released, alt || generic == 0x12 || generic == 0x79);
    registry::deliver(0, record::from_key(u16::from(scan), extended, released, vk, message, 0, devices::KEYBOARD));
}

/// Whether this process gets no legacy messages of the mouse (`mouse`)
/// or of the keyboard: it registered it with RIDEV_NOLEGACY.
pub fn no_legacy(ctx: &ApiContext, mouse: bool) -> bool {
    registry::any() && registry::no_legacy(ctx.shared.borrow().pid, if mouse { 2 } else { 6 })
}
