//! COMDLG32's PrintDlgA/W and PrintDlgExA/W (#2643): what the caller's
//! structure asks and gets back. The dialog itself is `printdlg_ui`, Page
//! Setup `pagesetup`; the printer is the one OTW has (`gdi::printer`),
//! whose DEVMODE and DEVNAMES they give.
//!
//! Measured (`scripts/windows-oracle/prndlg2643.c`, kept in
//! `testdata/prndlg2643-windows.txt`): the errors, PD_RETURNDEFAULT, the
//! DEVMODE and DEVNAMES blocks, and what PrintDlg's older dialog (the one
//! with a hook) writes when it ends. A cancelled dialog writes nothing but
//! PrintDlgEx's dwResultAction, 0.
//!
//! PrintDlgEx's answers after Print are its documentation's: the probe
//! could not press that button. So are its refusals of page ranges with
//! nowhere to put them and of a start page that is not there.
//!
//! Not as Windows: PrintDlgEx shows one page, not a property sheet, so a
//! caller's own pages (lphPropertyPages) are let go without being shown,
//! and there is no Apply; a program's templates are not used.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::memory::GuestMemoryAt;
use crate::kernel::pe::ImportName;
use crate::win32::gdi::printer::{self, Page};
use crate::win32::gdi::DcTarget;
use crate::win32::printdlg_ui::{self as ui, Choice, Range, Request};
use crate::win32::x64::{Layout, View, F};
use crate::win32::{filedlg, user, ApiContext, GuestMemory};

pub const PD_SELECTION: u32 = 0x1;
pub const PD_PAGENUMS: u32 = 0x2;
pub const PD_NOSELECTION: u32 = 0x4;
pub const PD_NOPAGENUMS: u32 = 0x8;
pub const PD_COLLATE: u32 = 0x10;
pub const PD_PRINTTOFILE: u32 = 0x20;
pub const PD_PRINTSETUP: u32 = 0x40;
pub const PD_RETURNDC: u32 = 0x100;
pub const PD_RETURNIC: u32 = 0x200;
pub const PD_RETURNDEFAULT: u32 = 0x400;
pub const PD_SHOWHELP: u32 = 0x800;
pub const PD_ENABLEPRINTHOOK: u32 = 0x1000;
pub const PD_USEDEVMODECOPIESANDCOLLATE: u32 = 0x4_0000;
pub const PD_DISABLEPRINTTOFILE: u32 = 0x8_0000;
pub const PD_HIDEPRINTTOFILE: u32 = 0x10_0000;
pub const PD_CURRENTPAGE: u32 = 0x40_0000;
pub const PD_NOCURRENTPAGE: u32 = 0x80_0000;

/// The flags the dialog's end writes; the others stay the caller's.
const CHOSEN: u32 = PD_SELECTION | PD_PAGENUMS | PD_CURRENTPAGE | PD_COLLATE | PD_PRINTTOFILE;

pub const CDERR_STRUCTSIZE: u32 = 0x0001;
pub const CDERR_INITIALIZATION: u32 = 0x0002;
pub const CDERR_NOHOOK: u32 = 0x000B;
pub const CDERR_DIALOGFAILURE: u32 = 0xFFFF;
pub const PDERR_RETDEFFAILURE: u32 = 0x1003;
pub const PDERR_INITFAILURE: u32 = 0x1006;

const S_OK: u32 = 0;
const E_HANDLE: u32 = 0x8007_0006;
const E_INVALIDARG: u32 = 0x8007_0057;
const E_OUTOFMEMORY: u32 = 0x8007_000E;

const START_PAGE_GENERAL: u32 = 0xFFFF_FFFF;
const PD_RESULT_PRINT: u32 = 1;

/// PRINTDLG up to nCopies: lStructSize, hwndOwner, hDevMode, hDevNames,
/// hDC, Flags, nFromPage, nToPage, nMinPage, nMaxPage, nCopies. (After it
/// the 32-bit structure is packed: [`PRINTDLG_HOOK`].)
const PRINTDLG: Layout = Layout::sized(&[F::D, F::P, F::P, F::P, F::P, F::D, F::W, F::W, F::W, F::W, F::W]);
/// Its size, and where lpfnPrintHook is: 32 and 64 bits.
const PRINTDLG_SIZE: [u32; 2] = [66, 120];
const PRINTDLG_HOOK: [u64; 2] = [42, 72];

/// PRINTDLGEX: lStructSize, hwndOwner, hDevMode, hDevNames, hDC, Flags,
/// Flags2, ExclusionFlags, nPageRanges, nMaxPageRanges, lpPageRanges,
/// nMinPage, nMaxPage, nCopies, hInstance, lpPrintTemplateName,
/// lpCallback, nPropertyPages, lphPropertyPages, nStartPage,
/// dwResultAction: 84 bytes, 136 in a 64-bit process.
#[rustfmt::skip]
const PRINTDLGEX: Layout = Layout::sized(&[
    F::D, F::P, F::P, F::P, F::P, F::D, F::D, F::D, F::D, F::D, F::P,
    F::D, F::D, F::D, F::P, F::P, F::P, F::D, F::P, F::D, F::D,
]);

// ── The DEVMODE and DEVNAMES blocks ──────────────────────────────────────

/// Where a global block's data is and its size (0, 0: no block).
pub fn block(ctx: &ApiContext, handle: u32) -> (u32, u32) {
    let heap = ctx.shared.borrow().heap.same();
    let data = heap.moveable(handle).map_or(handle, |m| m.data);
    match heap.size_of(data) {
        Some(size) if handle != 0 => (data, size),
        _ => (0, 0),
    }
}

/// `bytes` in the global block `handle`, or in one of its own when there
/// is none or it cannot be made large enough: the block (0: no memory).
fn put_block(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, bytes: &[u8]) -> u32 {
    // GMEM_MOVEABLE | GMEM_ZEROINIT.
    const FLAGS: u32 = 0x42;
    let size = bytes.len() as u32;
    let mut handle = handle;
    if block(ctx, handle).1 < size {
        if handle != 0 {
            handle = crate::win32::kernel32::global_realloc(ctx, memory, true, handle, size, FLAGS);
        }
        if handle == 0 {
            handle = crate::win32::kernel32::global_alloc(ctx, memory, true, FLAGS, size);
        }
    }
    let (data, room) = block(ctx, handle);
    if room < size {
        return 0;
    }
    let _ = memory.write_bytes_at(u64::from(data), bytes);
    handle
}

/// The page and copies the caller's DEVMODE asks for; the printer's own
/// without one.
pub fn page_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, wide: bool) -> (Page, Option<u32>) {
    const DM_COPIES_AT: u64 = 22;
    let (data, size) = block(ctx, handle);
    if size < if wide { printer::DEVMODEW_SIZE } else { printer::DEVMODEA_SIZE } {
        return (Page::default(), None);
    }
    let fields = u64::from(data) + if wide { 64 } else { 32 };
    let mut copies = None;
    if memory.read_u32_at(fields + 8).unwrap_or(0) & printer::DM_COPIES != 0 {
        copies = memory.read_u16_at(fields + DM_COPIES_AT).map(|n| u32::from(n).max(1));
    }
    (printer::read_devmode(memory, u64::from(data), wide, Page::default()), copies)
}

/// A DEVNAMES of the printer's: its strings' places (characters from the
/// start; the ANSI ones begin at even places, as on Windows) and
/// DN_DEFAULTPRN, then the driver, the device and the port.
pub fn devnames(wide: bool, to_file: bool) -> Vec<u8> {
    let port = if to_file { "FILE:" } else { printer::PORT };
    let mut out = vec![0u8; 8];
    let mut places = [0u16; 3];
    for (place, text) in places.iter_mut().zip(["winspool", printer::NAME, port]) {
        if out.len() % 2 != 0 {
            out.push(0);
        }
        *place = (out.len() / if wide { 2 } else { 1 }) as u16;
        if wide {
            out.extend(text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        } else {
            out.extend(text.bytes().chain([0]));
        }
    }
    for (index, value) in places.into_iter().chain([1]).enumerate() {
        out[index * 2..index * 2 + 2].copy_from_slice(&value.to_le_bytes());
    }
    out
}

/// The caller's hDevMode and hDevNames for `page`: its own blocks filled,
/// or new ones. None: no memory.
pub fn give_blocks(ctx: &ApiContext, memory: &mut dyn GuestMemory, (mode, names): (u32, u32), wide: bool, page: Page, to_file: bool) -> Option<(u32, u32)> {
    let size = if wide { printer::DEVMODEW_SIZE } else { printer::DEVMODEA_SIZE };
    let mode = put_block(ctx, memory, mode, &vec![0; size as usize]);
    let names = put_block(ctx, memory, names, &devnames(wide, to_file));
    if mode == 0 || names == 0 {
        return None;
    }
    printer::write_devmode(memory, u64::from(block(ctx, mode).0), wide, page);
    Some((mode, names))
}

/// PD_RETURNDC and PD_RETURNIC: a DC of the printer's for `page`.
fn printer_dc(ctx: &ApiContext, flags: u32, page: Page) -> Option<u32> {
    (flags & (PD_RETURNDC | PD_RETURNIC) != 0).then(|| {
        let mut shared = ctx.shared.borrow_mut();
        let dc = shared.gdi.new_dc(DcTarget::Info);
        shared.gdi.printers.insert(dc, page);
        dc
    })
}

/// Flags as the dialog's end leaves them. (Collate is for more copies
/// than one.)
fn chosen_flags(flags: u32, choice: &Choice) -> u32 {
    let range = match choice.range {
        Range::All => 0,
        Range::Selection => PD_SELECTION,
        Range::Current => PD_CURRENTPAGE,
        Range::Pages => PD_PAGENUMS,
    };
    let collate = if choice.collate && choice.copies > 1 { PD_COLLATE } else { 0 };
    let file = if choice.to_file { PD_PRINTTOFILE } else { 0 };
    flags & !CHOSEN | range | collate | file
}

// ── PrintDlg ─────────────────────────────────────────────────────────────

/// PrintDlgA/W: the PRINTDLG at `pd` (whole: a 64-bit program's may be
/// above 4 GiB) shown as a dialog, or with PD_RETURNDEFAULT filled with
/// the printer's defaults. TRUE, or FALSE (CommDlgExtendedError says why,
/// 0 when cancelled).
pub fn print_dlg(ctx: &ApiContext, memory: &mut dyn GuestMemory, pd: u64, wide: bool) -> u32 {
    filedlg::set_extended_error(ctx, 0);
    let fail = |code: u32| {
        filedlg::set_extended_error(ctx, code);
        0
    };
    if pd == 0 {
        return fail(CDERR_INITIALIZATION);
    }
    let width = usize::from(memory.ptr_size() == 8);
    let view = View::new_at(memory, &PRINTDLG, pd);
    if view.get32(memory, 0) != PRINTDLG_SIZE[width] {
        return fail(CDERR_STRUCTSIZE);
    }
    let owner = view.get32(memory, 1);
    let flags = view.get32(memory, 5);
    let blocks = (view.get32(memory, 2), view.get32(memory, 3));
    let hook_at = pd + PRINTDLG_HOOK[width];
    let hook = if width == 1 { memory.read_u64_at(hook_at).unwrap_or(0) } else { u64::from(memory.read_u32_at(hook_at).unwrap_or(0)) };
    if owner != 0 && !user::is_window(ctx, owner) {
        return fail(CDERR_DIALOGFAILURE);
    }
    let mut page = Page::default();
    let mut to_file = false;
    if flags & PD_RETURNDEFAULT != 0 {
        if blocks != (0, 0) {
            return fail(PDERR_RETDEFFAILURE);
        }
    } else {
        if flags & PD_ENABLEPRINTHOOK != 0 && hook == 0 {
            return fail(CDERR_NOHOOK);
        }
        let number = |memory: &mut dyn GuestMemory, index: usize| view.get32(memory, index);
        let (from, to, min, max) = (number(memory, 6), number(memory, 7), number(memory, 8), number(memory, 9));
        let inside = |n: u32| (min..=max).contains(&n);
        if flags & PD_NOPAGENUMS == 0 && (min > max || flags & PD_PAGENUMS != 0 && !(inside(from) && inside(to))) {
            return fail(PDERR_INITFAILURE);
        }
        let (asked, copies) = page_of(ctx, memory, blocks.0, wide);
        page = asked;
        if flags & PD_PRINTSETUP != 0 {
            // The printer's own settings only: its page.
            match crate::win32::pagesetup::ask_page(ctx, memory, owner, page) {
                Some(chosen) => page = chosen,
                None => return 0,
            }
        } else {
            let request = Request {
                ex: false,
                wide,
                owner,
                flags,
                page,
                pages: vec![(from, to)],
                limits: (min, max),
                most: 1,
                copies: copies.unwrap_or(number(memory, 10)),
                hook: if flags & PD_ENABLEPRINTHOOK != 0 { crate::win32::x64::code(ctx, memory, hook) } else { 0 },
                callback: 0,
                structure: pd,
            };
            let Some(choice) = ui::ask(ctx, memory, &request) else { return 0 };
            view.set(memory, 5, chosen_flags(flags, &choice));
            if let (Range::Pages, Some(&(from, to))) = (choice.range, choice.pages.first()) {
                view.set(memory, 6, from);
                view.set(memory, 7, to);
            }
            view.set(memory, 10, choice.copies);
            page = choice.page;
            to_file = choice.to_file;
        }
    }
    let Some((mode, names)) = give_blocks(ctx, memory, blocks, wide, page, to_file) else {
        return fail(PDERR_INITFAILURE);
    };
    view.set(memory, 2, mode);
    view.set(memory, 3, names);
    if let Some(dc) = printer_dc(ctx, flags, page) {
        view.set(memory, 4, dc);
    }
    1
}

// ── PrintDlgEx ───────────────────────────────────────────────────────────

/// PrintDlgExA/W: the PRINTDLGEX at `pd`, an HRESULT. S_OK for a
/// cancelled dialog too: dwResultAction says which button ended it.
pub fn print_dlg_ex(ctx: &ApiContext, memory: &mut dyn GuestMemory, pd: u64, wide: bool) -> u32 {
    filedlg::set_extended_error(ctx, 0);
    if pd == 0 {
        return E_INVALIDARG;
    }
    let view = View::new_at(memory, &PRINTDLGEX, pd);
    if view.get32(memory, 0) != PRINTDLGEX.size(memory.ptr_size() == 8) {
        return E_INVALIDARG;
    }
    let owner = view.get32(memory, 1);
    if !user::is_window(ctx, owner) {
        return E_HANDLE;
    }
    // (The ANSI function takes any dwResultAction.)
    if wide && view.get32(memory, 20) != 0 {
        return E_INVALIDARG;
    }
    let flags = view.get32(memory, 5);
    let blocks = (view.get32(memory, 2), view.get32(memory, 3));
    let (count, most, ranges) = (view.get32(memory, 8), view.get32(memory, 9), view.get(memory, 10));
    let (own_pages, own_at, start) = (view.get32(memory, 17), view.get(memory, 18), view.get32(memory, 19));
    if flags & PD_NOPAGENUMS == 0 && (most == 0 || ranges == 0 || count > most) || start != START_PAGE_GENERAL && start >= own_pages {
        return E_INVALIDARG;
    }
    let mut page = Page::default();
    let mut to_file = false;
    let mut action = 0;
    if flags & PD_RETURNDEFAULT != 0 {
        if blocks != (0, 0) {
            return E_INVALIDARG;
        }
    } else {
        let (asked, copies) = page_of(ctx, memory, blocks.0, wide);
        page = asked;
        let mut pages = Vec::new();
        if flags & PD_NOPAGENUMS == 0 {
            for index in 0..u64::from(count) {
                let mut number = |at: u64| memory.read_u32_at(ranges + index * 8 + at).unwrap_or(0);
                pages.push((number(0), number(4)));
            }
        }
        let request = Request {
            ex: true,
            wide,
            owner,
            flags,
            page,
            pages,
            limits: (view.get32(memory, 11), view.get32(memory, 12)),
            most,
            copies: copies.unwrap_or(view.get32(memory, 13)),
            hook: 0,
            callback: view.get(memory, 16),
            structure: pd,
        };
        let choice = ui::ask(ctx, memory, &request);
        // The caller's own pages end with the dialog.
        for index in 0..own_pages.min(100) {
            let at = own_at + u64::from(index * memory.ptr_size());
            let sheet_page = if memory.ptr_size() == 8 { memory.read_u64_at(at).unwrap_or(0) as u32 } else { memory.read_u32_at(at).unwrap_or(0) };
            if own_at != 0 && sheet_page != 0 {
                let _ = crate::win32::dispatch_with_memory(ctx, memory, "COMCTL32.dll", &ImportName::ByName("DestroyPropertySheetPage".into()), &[sheet_page], 0);
            }
        }
        view.set(memory, 20, 0);
        let Some(choice) = choice else { return S_OK };
        view.set(memory, 5, chosen_flags(flags, &choice));
        if choice.range == Range::Pages && flags & PD_NOPAGENUMS == 0 {
            view.set(memory, 8, choice.pages.len() as u32);
            for (index, (from, to)) in choice.pages.iter().enumerate() {
                let at = ranges + index as u64 * 8;
                let _ = memory.write_bytes_at(at, &[from.to_le_bytes(), to.to_le_bytes()].concat());
            }
        }
        view.set(memory, 13, choice.copies);
        page = choice.page;
        to_file = choice.to_file;
        action = PD_RESULT_PRINT;
    }
    let Some((mode, names)) = give_blocks(ctx, memory, blocks, wide, page, to_file) else {
        return E_OUTOFMEMORY;
    };
    view.set(memory, 2, mode);
    view.set(memory, 3, names);
    if let Some(dc) = printer_dc(ctx, flags, page) {
        view.set(memory, 4, dc);
    }
    view.set(memory, 20, action);
    S_OK
}

/// A message to a common dialog of this file's family its hook did not
/// take: Find and Replace, Print, Page Setup. None: not one's.
pub fn dialog_message(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, msg: u32, wparam: u32, lparam: u32) -> Option<u32> {
    // WM_DESTROY, WM_NOTIFY, WM_HELP, WM_NCDESTROY, WM_INITDIALOG,
    // WM_COMMAND.
    if !matches!(msg, 0x02 | 0x4E | 0x53 | 0x82 | 0x110 | 0x111) {
        return None;
    }
    crate::win32::finddlg::message(ctx, memory, dialog, msg, wparam)
        .or_else(|| ui::message(ctx, memory, dialog, msg, wparam, lparam))
        .or_else(|| crate::win32::pagesetup::message(ctx, memory, dialog, msg, wparam))
}

#[cfg(test)]
#[path = "printdlg_testing.rs"]
pub(crate) mod testing;

#[cfg(test)]
#[path = "printdlg_tests.rs"]
mod tests;
