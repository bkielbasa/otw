//! The descriptors a C runtime hands the programs it starts (#2145).
//!
//! `_spawn*`, `_exec*` and `system` pass the caller's descriptor table to
//! the child in STARTUPINFO's `cbReserved2`/`lpReserved2`, and the child's
//! C runtime takes it in before its first use of a descriptor, so the
//! numbers a parent puts on a child's command line name the same pipes
//! and files there (GLib's `g_spawn`, GIMP's plug-ins:
//! `-gimp … READ_FD WRITE_FD`). As Windows does it (`crt2145.c`, Server
//! 2025 and 2022, x64 and x86, `notes/crt2145.md`):
//!
//! - The block is an `int` count, then a flag byte for each descriptor,
//!   then each one's handle, pointer-sized and unaligned. The count is the
//!   size of the table (64 for a program with fewer than 64 descriptors),
//!   not the highest one open.
//! - A slot's flags are the C runtime's: `FOPEN` 0x01, `FPIPE` 0x08,
//!   `FAPPEND` 0x20, `FDEV` 0x40 (a console or NUL), `FTEXT` 0x80 (text,
//!   UTF-16 and UTF-8 alike). A closed descriptor and one opened
//!   `_O_NOINHERIT` are flags 0 with the handle -1; `_P_DETACH` makes 0,
//!   1 and 2 so too.
//! - The child takes a slot with `FOPEN` and a handle that is neither -1
//!   nor -2 when it is a pipe (`FPIPE`, taken as it is) or a handle the
//!   child has. 0, 1 and 2 taken are those handles even when the standard
//!   handles are others, always in text mode; those not taken are the
//!   standard handles. Others are in text mode when `FTEXT` says so,
//!   binary otherwise.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::SharedState;

pub(super) const FOPEN: u8 = 0x01;
pub(super) const FPIPE: u8 = 0x08;
pub(super) const FNOINHERIT: u8 = 0x10;
pub(super) const FAPPEND: u8 = 0x20;
pub(super) const FDEV: u8 = 0x40;
pub(super) const FTEXT: u8 = 0x80;

/// INVALID_HANDLE_VALUE: a slot with nothing.
const NO_HANDLE: u64 = u64::MAX;
/// `_NO_CONSOLE_FILENO`: a standard descriptor without a handle.
const NO_CONSOLE: u64 = u64::MAX - 1;

/// The C runtime's table grows by arrays of this many descriptors.
const TABLE_STEP: usize = 64;

/// One descriptor of the block: its flags and its handle (sign-extended:
/// -1 is [`NO_HANDLE`] at either width).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Slot {
    pub flags: u8,
    pub handle: u64,
}

impl Slot {
    pub(super) const NONE: Slot = Slot { flags: 0, handle: NO_HANDLE };
}

/// The block for `slots`, handles `width` bytes each.
pub(super) fn encode(slots: &[Slot], width: usize) -> Vec<u8> {
    let mut bytes = (slots.len() as i32).to_le_bytes().to_vec();
    bytes.extend(slots.iter().map(|slot| slot.flags));
    for slot in slots {
        bytes.extend_from_slice(&slot.handle.to_le_bytes()[..width]);
    }
    bytes
}

/// The slots of a block, handles `width` bytes each: as many as the count
/// says (`0..8192`) and the block holds (the handles begin after the
/// count's flags).
pub(super) fn decode(block: &[u8], width: usize) -> Vec<Slot> {
    if crate::win32::sync::crt_block_ends_start_up(block) != Some(false) {
        return Vec::new();
    }
    let count = i32::from_le_bytes([block[0], block[1], block[2], block[3]]) as usize;
    let mut slots = Vec::new();
    for index in 0..count {
        let at = 4 + count + index * width;
        let (Some(&flags), Some(bytes)) = (block.get(4 + index), block.get(at..at + width)) else {
            break;
        };
        let mut wide = [0u8; 8];
        wide[..width].copy_from_slice(bytes);
        let mut handle = u64::from_le_bytes(wide);
        if width == 4 {
            handle = handle as u32 as i32 as i64 as u64;
        }
        slots.push(Slot { flags, handle });
    }
    slots
}

/// The slot the caller's descriptor `fd` makes.
fn slot_of(ctx: &ApiContext, fd: i32) -> Slot {
    match entry_of(ctx, fd) {
        slot if slot.flags & FNOINHERIT != 0 => Slot::NONE,
        slot => slot,
    }
}

/// What the C runtime's own table says of descriptor `fd` (MSVCRT's
/// `__pioinfo`, `ioinfo`): as a child's slot, and FNOINHERIT with it.
pub(super) fn entry_of(ctx: &ApiContext, fd: i32) -> Slot {
    if std_lost(ctx, fd) {
        return Slot::NONE;
    }
    let Some(open) = fd_of(ctx, fd) else {
        return Slot::NONE;
    };
    let (mode, kept) = state(ctx, |s| s.fd_text.get(&fd).map_or((textmode::Mode::Text, 0), |t| (t.mode, t.flags)));
    let text = if mode == textmode::Mode::Binary { 0 } else { FTEXT };
    let (kind, handle) = match open {
        // The console's: GetStdHandle's value.
        Fd::Std(index) => (FDEV, ctx.shared.borrow().std_value(index as usize)),
        Fd::File(handle) if crt::is_null_handle(ctx, handle) => (FDEV, handle),
        Fd::File(handle) if is_pipe(ctx, fd) => (FPIPE, handle),
        Fd::File(handle) => (0, handle),
    };
    Slot { flags: FOPEN | kind | text | (kept & (FAPPEND | FNOINHERIT)), handle: handle as i32 as i64 as u64 }
}

/// The block a child gets of the caller's descriptors (`detach`:
/// `_P_DETACH`'s, without the standard three), its handles the caller's
/// width.
pub(super) fn block_of(ctx: &ApiContext, memory: &dyn GuestMemory, detach: bool) -> Vec<u8> {
    let highest = state(ctx, |s| s.fds.keys().copied().max()).unwrap_or(0).max(2) as usize;
    let count = (highest / TABLE_STEP + 1) * TABLE_STEP;
    let mut slots: Vec<Slot> = (0..count as i32).map(|fd| slot_of(ctx, fd)).collect();
    if detach {
        slots[..3].fill(Slot::NONE);
    }
    encode(&slots, memory.ptr_size() as usize)
}

/// Whether the process has `handle` as one of its own (a file, a NUL
/// device, or an object of `kobj`'s: a pipe's end).
fn has_handle(shared: &SharedState, handle: u64) -> bool {
    let Ok(handle) = u32::try_from(handle) else { return false };
    shared.files.contains_key(&handle)
        || shared.file_paths.contains_key(&handle)
        || crate::win32::kobj::with(|k| k.owns(shared.pid, handle))
}

/// Whether the process's `lpReserved2` block ends the UCRT's start-up
/// (`crt2874.c`, #2907): a count of 8192 or more, or negative.
pub(super) fn block_ends_start_up(ctx: &ApiContext) -> bool {
    ctx.shared.borrow().startup_crt_block.as_deref().and_then(crate::win32::sync::crt_block_ends_start_up) == Some(true)
}

/// End the process with `0xC0000409` (`FAST_FAIL`) at the UCRT's start-up
/// when its `lpReserved2` block has a count of 8192 or more, or negative
/// (#2907).
pub(super) fn start_up(ctx: &ApiContext) -> Option<u32> {
    if !block_ends_start_up(ctx) {
        return None;
    }
    state(ctx, |s| s.invalid.end_start_up());
    if !state(ctx, |s| s.invalid.take_reported()) {
        eprintln!("{}", crate::win32::sync::startup_note(ctx));
        eprintln!("[ucrt] start-up: an invalid lpReserved2 count: the program ends ({:#x})", invalid::FAST_FAIL);
    }
    Some(invalid::FAST_FAIL)
}

/// Take in the descriptors the process's parent handed it
/// (`startup_crt_block`), once, before its C runtime's first look at its
/// table.
pub(super) fn adopt(shared: &mut SharedState) {
    shared.ext.get_mut::<super::hooks::CrtProcessState>().ucrt.adopted = true;
    let Some(block) = shared.startup_crt_block.clone() else { return };
    if crate::win32::sync::crt_block_ends_start_up(&block) == Some(true) {
        let ucrt = &mut shared.ext.get_mut::<super::hooks::CrtProcessState>().ucrt;
        if ucrt.invalid.in_ucrt() {
            ucrt.invalid.end_start_up();
        }
        return;
    }
    let width = if shared.x64 { 8 } else { 4 };
    for (fd, slot) in decode(&block, width).into_iter().enumerate() {
        if slot.flags & FOPEN == 0 || slot.handle == NO_HANDLE || slot.handle == NO_CONSOLE {
            continue;
        }
        if slot.flags & FPIPE == 0 && !has_handle(shared, slot.handle) {
            continue;
        }
        // (OTW's handles are 32-bit: one that is not is none of its.)
        let Ok(handle) = u32::try_from(slot.handle) else { continue };
        let fd = fd as i32;
        let standard = fd <= 2;
        // A standard descriptor on its own standard handle stays as it
        // is (the console's, when it is that).
        if standard && handle == shared.std_value(fd as usize) {
            continue;
        }
        let mode = if standard || slot.flags & FTEXT != 0 { textmode::Mode::Text } else { textmode::Mode::Binary };
        let ucrt = &mut shared.ext.get_mut::<super::hooks::CrtProcessState>().ucrt;
        ucrt.fds.insert(fd, Fd::File(handle));
        ucrt.fd_text.insert(fd, FdText { mode, flags: slot.flags & FAPPEND, ..FdText::default() });
    }
}
