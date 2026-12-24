//! Text between UTF-8, UTF-16 and the ANSI code page, a W caller's text beside its ANSI copy, strings in guest memory and a call's temporary copies.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// MultiByteToWideChar's code page for UTF-8, and the flag that makes an
/// invalid sequence an error (ERROR_NO_UNICODE_TRANSLATION) instead of
/// U+FFFD; the only flag UTF-8 takes (any other: ERROR_INVALID_FLAGS).
pub const CP_UTF8: u32 = 65001;

/// The most characters a text copied between a W function and its ANSI
/// version has room for: 32768, a path's limit and more than any window
/// text. The program's count may be anything; Windows writes only what
/// the text needs, and OTW's copy is not made gigabytes long for it
/// (#348).
pub const TEXT_LARGEST: u32 = 32768;
pub const MB_ERR_INVALID_CHARS: u32 = 8;

/// UTF-8 as UTF-16, as MultiByteToWideChar(CP_UTF8) converts it, and
/// whether it was all valid: each invalid sequence (a stray continuation
/// byte, a sequence cut short, an overlong form, a surrogate, past
/// U+10FFFF) is one U+FFFD. Shared by the call with the process's lock and
/// the one without it (`lockless`), so the two cannot differ.
pub fn utf8_to_wide(bytes: &[u8]) -> (Vec<u16>, bool) {
    match core::str::from_utf8(bytes) {
        Ok(text) => (text.encode_utf16().collect(), true),
        Err(_) => (String::from_utf8_lossy(bytes).encode_utf16().collect(), false),
    }
}

/// UTF-16 as the ANSI text OTW holds for itself (a W function's
/// arguments to the A one, a menu's or window's text, the shell's): the
/// code page, with `SYMBOLS` at their bytes, '?' for what it lacks; a
/// byte-order mark left out. What a program is given converts with
/// `wide_to_cp` instead.
pub fn wide_to_ansi(units: &[u16]) -> Vec<u8> {
    units
        .iter()
        .filter(|&&unit| unit != 0xFEFF) // byte-order mark / zero-width no-break space
        .map(|&unit| match held_byte(unit) {
            Some(byte) => byte,
            None => {
                if std::env::var_os("OTW_TRACE_UNMAPPED").is_some() {
                    eprintln!("[unicode] no ANSI form for U+{unit:04X}");
                }
                b'?'
            }
        })
        .collect()
}

/// A unit's byte in the ANSI text OTW holds: the code page's, else a
/// symbol's (`SYMBOLS`).
fn held_byte(unit: u16) -> Option<u8> {
    cp_byte(ACP, unit).or_else(|| SYMBOLS.iter().find(|(c, _)| *c == unit).map(|(_, b)| *b))
}

/// UTF-16 text as ANSI with one byte for each unit (a character the code
/// page lacks, each half of a surrogate pair, a byte-order mark: '?'), as
/// OTW holds it (`wide_to_ansi`): a list item's, what the built-in font
/// draws of a control's text, whose offsets are its UTF-16 text's (#668).
pub fn ansi_per_unit(units: &[u16]) -> Vec<u8> {
    units.iter().map(|&unit| ansi_byte(unit)).collect()
}

/// A UTF-16 unit's byte in the ANSI text OTW holds ('?' if it has none).
pub fn ansi_byte(unit: u16) -> u8 {
    held_byte(unit).unwrap_or(b'?')
}

/// A window's UTF-16 text as the ANSI text WM_GETTEXT gives (GetWindowTextA),
/// one byte for each unit: as `ansi_per_unit`, but a character the code
/// page lacks as its best fit, as Windows' RtlUnicodeToMultiByteN gives it
/// (#707). OTW's symbols keep their bytes (a W caller further out gets the
/// text whole, `wide_reply`).
pub fn fit_per_unit(units: &[u16]) -> Vec<u8> {
    units.iter().map(|&unit| held_byte(unit).or_else(|| cp_fit_byte(ACP, unit)).unwrap_or(b'?')).collect()
}

/// Whether `units` say more than their ANSI form `ansi` does (characters
/// the code page lacks).
pub(super) fn says_more(ansi: &[u8], units: &[u16]) -> bool {
    cp_to_wide(ACP, ansi) != units
}

/// The UTF-16 text a W function or message passes on as `ansi` to an
/// ANSI one, while that call lasts (`ApiContext`'s `wide_arg`): what an
/// EDIT control given `ansi` by WM_SETTEXT or EM_REPLACESEL keeps
/// (#668). None: `ansi` is all there is.
pub fn wide_arg(ctx: &ApiContext, ansi: &[u8]) -> Option<Vec<u16>> {
    let shared = ctx.shared.borrow();
    shared.gui.wide_arg.as_ref().filter(|(a, _)| a == ansi).map(|(_, units)| units.clone())
}

/// The text `ansi` a window is given (WM_SETTEXT, LB_ADDSTRING...) as
/// UTF-16: a W caller's whole (`wide_arg`), else through the code page.
pub fn text_units(ctx: &ApiContext, ansi: &[u8]) -> Vec<u16> {
    text_units_in(ctx, ansi, ACP)
}

/// `text_units` with a program's text in `code_page` (an ANSI EDIT's,
/// #696).
pub fn text_units_in(ctx: &ApiContext, ansi: &[u8], code_page: u32) -> Vec<u16> {
    wide_arg(ctx, ansi).unwrap_or_else(|| cp_to_wide(code_page, ansi))
}

/// A window's title (kept as a string) as UTF-16 with one unit for each
/// byte of its ANSI form (`string_to_ansi`): without byte-order marks.
pub fn title_units(title: &str) -> Vec<u16> {
    title.encode_utf16().filter(|&unit| unit != 0xFEFF).collect()
}

/// Offer `units` (passed on as `ansi`) as `wide_arg` for a call; what to
/// put back after it (`restore_wide_arg`). An offer of the same ANSI text
/// made further out stays: it is the original, this perhaps a copy that
/// went through the code page already.
pub(super) fn offer_wide_arg(ctx: &ApiContext, ansi: &[u8], units: &[u16]) -> Option<Option<(Vec<u8>, Vec<u16>)>> {
    let mut shared = ctx.shared.borrow_mut();
    if !says_more(ansi, units) || shared.gui.wide_arg.as_ref().is_some_and(|(a, _)| a == ansi) {
        return None;
    }
    Some(shared.gui.wide_arg.replace((ansi.to_vec(), units.to_vec())))
}

pub(super) fn restore_wide_arg(ctx: &ApiContext, previous: Option<Option<(Vec<u8>, Vec<u16>)>>) {
    if let Some(previous) = previous {
        ctx.shared.borrow_mut().gui.wide_arg = previous;
    }
}

/// Run `call` with `units` offered as what `ansi` says in UTF-16
/// (`wide_arg`): a control passing text on to another window of its own
/// (a combo box to its edit and list, #861) passes it whole.
pub fn with_text<R>(ctx: &ApiContext, ansi: &[u8], units: &[u16], call: impl FnOnce() -> R) -> R {
    let offered = offer_wide_arg(ctx, ansi, units);
    let result = call();
    restore_wide_arg(ctx, offered);
    result
}

/// A window answered WM_GETTEXT or EM_GETLINE with `ansi`, which is
/// `units` in UTF-16: a W caller it goes back to gets `units` (#668).
pub fn wide_reply(ctx: &ApiContext, ansi: &[u8], units: &[u16]) {
    ctx.shared.borrow_mut().gui.wide_reply = says_more(ansi, units).then(|| (ansi.to_vec(), units.to_vec()));
}

/// The UTF-16 form of `ansi`, an answer just read back: the one the
/// window gave (`wide_reply`) when it is that text, else the code page's.
pub(super) fn reply_units(ctx: &ApiContext, ansi: &[u8]) -> Vec<u16> {
    match ctx.shared.borrow_mut().gui.wide_reply.take() {
        Some((a, units)) if a == ansi => units,
        _ => ansi_to_wide(ansi),
    }
}

/// ANSI text (Windows-1252, with OTW's symbols) as a Rust string.
pub fn ansi_to_string(bytes: &[u8]) -> String {
    String::from_utf16_lossy(&ansi_to_wide(bytes))
}

/// A Rust string as Windows gives it to a program in the ANSI code page
/// (RtlUnicodeToMultiByteN: GetCommandLineA, the A file and registry
/// functions): a character the code page lacks as its best fit, else '?'
/// (`wide_to_cp`), #707.
pub fn string_to_cp(text: &str) -> Vec<u8> {
    wide_to_cp(ACP, &text.encode_utf16().collect::<Vec<_>>())
}

/// `text` in the ANSI code page when the code page says all of it (its
/// bytes read back as `text`), else None: for a file or structure that
/// holds text in the code page or, when that would lose some, in UTF-16
/// (an INI file, a STRRET, #728, #703). OTW's symbols are no program's
/// characters: text with them is not said by the code page (#777).
pub fn string_to_cp_exact(text: &str) -> Option<Vec<u8>> {
    let units: Vec<u16> = text.encode_utf16().collect();
    let bytes = wide_to_cp(ACP, &units);
    (cp_to_wide(ACP, &bytes) == units).then_some(bytes)
}

/// A Rust string as the ANSI text OTW holds for itself (`wide_to_ansi`:
/// OTW's symbols at their bytes, '?' for what the code page lacks). Text
/// a program is given converts with `string_to_cp` (#707, #777).
pub fn string_to_ansi(text: &str) -> Vec<u8> {
    wide_to_ansi(&text.encode_utf16().collect::<Vec<_>>())
}

/// The ANSI text OTW holds as UTF-16 (`wide_to_ansi`'s other way): the
/// code page, with `SYMBOLS` at their bytes. A program's text converts
/// with `cp_to_wide` instead.
pub fn ansi_to_wide(bytes: &[u8]) -> Vec<u16> {
    bytes
        .iter()
        .map(|&byte| match SYMBOL_BYTES.contains(&byte) {
            true => SYMBOLS[usize::from(byte - SYMBOL_BYTES.start())].0,
            false => cp_unit(ACP, byte),
        })
        .collect()
}

/// Read a NUL-terminated UTF-16 string (at most 32K characters).
pub fn read_wstr(memory: &mut dyn GuestMemory, va: u32) -> Vec<u16> {
    let mut units = Vec::new();
    if va == 0 {
        return units;
    }
    let mut offset = 0u32;
    while units.len() < 32768 {
        let Some(bytes) = memory.read_bytes(va.wrapping_add(offset), 64) else {
            break;
        };
        for pair in bytes.chunks_exact(2) {
            let unit = u16::from_le_bytes([pair[0], pair[1]]);
            if unit == 0 {
                return units;
            }
            units.push(unit);
        }
        offset += 64;
    }
    units
}

/// Read a NUL-terminated UTF-16 string of any length (a document an
/// EDIT is handed with EM_SETHANDLE, #678), a page at a time: no page past
/// the string's own is read.
pub fn read_long_wstr(memory: &mut dyn GuestMemory, va: u32) -> Vec<u16> {
    const LIMIT: u32 = 1 << 28;
    let mut units = Vec::new();
    if va == 0 {
        return units;
    }
    let mut odd: Option<u8> = None;
    let mut offset = 0u32;
    while offset < LIMIT {
        let at = va.wrapping_add(offset);
        let chunk = 0x1000 - (at & 0xFFF);
        let Some(bytes) = memory.read_bytes(at, chunk as usize) else {
            break;
        };
        let mut bytes = bytes.as_slice();
        if let Some(low) = odd.take() {
            let Some((&high, rest)) = bytes.split_first() else { break };
            let unit = u16::from_le_bytes([low, high]);
            if unit == 0 {
                return units;
            }
            units.push(unit);
            bytes = rest;
        }
        for pair in bytes.chunks(2) {
            if pair.len() == 1 {
                odd = Some(pair[0]);
                break;
            }
            let unit = u16::from_le_bytes([pair[0], pair[1]]);
            if unit == 0 {
                return units;
            }
            units.push(unit);
        }
        offset = offset.wrapping_add(chunk);
    }
    units
}

pub(super) fn read_wide_n(memory: &mut dyn GuestMemory, va: u32, count: usize) -> Vec<u16> {
    memory
        .read_bytes(va, count.min(32768) * 2)
        .unwrap_or_default()
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect()
}

/// Write UTF-16 units, followed by a NUL when `nul`.
pub fn write_wide(memory: &mut dyn GuestMemory, va: u32, units: &[u16], nul: bool) {
    let mut bytes: Vec<u8> = units.iter().flat_map(|unit| unit.to_le_bytes()).collect();
    if nul {
        bytes.extend_from_slice(&[0, 0]);
    }
    let _ = memory.write_bytes(va, &bytes);
}

// ── At whole addresses ──────────────────────────────────────────────────
//
// A 64-bit program's strings and buffers may lie above 4 GiB, where their
// address cut to 32 bits is other memory (#1919): these take the address
// whole (`x64::whole_arg`); below 4 GiB each is its 32-bit form.

/// `read_wstr` at a whole address.
pub fn read_wstr_at(memory: &mut dyn GuestMemory, va: u64) -> Vec<u16> {
    if let Ok(low) = u32::try_from(va) {
        return read_wstr(memory, low);
    }
    let mut units = Vec::new();
    let mut at = va;
    while units.len() < 32768 {
        // (Each piece within its page: a string ending just before an
        // unmapped page is read whole.)
        let piece = ((0x1000 - (at & 0xFFF)).min(64) & !1).max(2);
        let Some(bytes) = memory.read_bytes_at(at, piece as usize) else {
            break;
        };
        for pair in bytes.chunks_exact(2) {
            let unit = u16::from_le_bytes([pair[0], pair[1]]);
            if unit == 0 {
                return units;
            }
            units.push(unit);
        }
        at = at.wrapping_add(piece);
    }
    units
}

/// `read_wide_n` at a whole address.
pub fn read_wide_n_at(memory: &mut dyn GuestMemory, va: u64, count: usize) -> Vec<u16> {
    memory
        .read_bytes_at(va, count.min(32768) * 2)
        .unwrap_or_default()
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect()
}

/// `write_wide` at a whole address.
pub fn write_wide_at(memory: &mut dyn GuestMemory, va: u64, units: &[u16], nul: bool) {
    if let Ok(low) = u32::try_from(va) {
        return write_wide(memory, low, units, nul);
    }
    let mut bytes: Vec<u8> = units.iter().flat_map(|unit| unit.to_le_bytes()).collect();
    if nul {
        bytes.extend_from_slice(&[0, 0]);
    }
    let _ = memory.write_bytes_at(va, &bytes);
}

/// Copy an ANSI string to a UTF-16 buffer of `capacity` characters
/// (including the NUL), truncating like Win32.
pub(super) fn store_wide_at(memory: &mut dyn GuestMemory, va: u64, ansi: &[u8], capacity: u32) {
    if va == 0 || capacity == 0 {
        return;
    }
    let count = ansi.len().min(capacity as usize - 1);
    write_wide_at(memory, va, &ansi_to_wide(&ansi[..count]), true);
}

/// `ansi_arg` of a string at a whole address (a resource or atom name
/// passes through).
pub(super) fn ansi_arg_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, temps: &mut Temps, va: u64) -> u32 {
    if va < 0x10000 {
        return va as u32;
    }
    let text = wide_to_ansi(&read_wstr_at(memory, va));
    temps.bytes(ctx, memory, &text)
}

/// `path_arg` of a path at a whole address.
pub(super) fn path_arg_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, temps: &mut Temps, va: u64) -> u32 {
    if va < 0x10000 {
        return va as u32;
    }
    let path = crate::win32::crt::wide_path(&read_wstr_at(memory, va));
    temps.bytes(ctx, memory, &path)
}

/// Guest heap blocks that live for one call.
#[derive(Default)]
pub(super) struct Temps(pub(super) Vec<u32>);

impl Temps {
    pub(super) fn alloc(&mut self, ctx: &ApiContext, size: u32) -> u32 {
        let block = ctx.shared.borrow_mut().heap.alloc(size.max(4)).unwrap_or(0);
        if block != 0 {
            self.0.push(block);
        }
        block
    }

    pub(super) fn bytes(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory, bytes: &[u8]) -> u32 {
        let block = self.alloc(ctx, bytes.len() as u32 + 2);
        let _ = memory.write_bytes(block, bytes);
        let _ = memory.write_bytes(block + bytes.len() as u32, &[0, 0]);
        block
    }

    pub(super) fn wide(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory, units: &[u16]) -> u32 {
        let block = self.alloc(ctx, units.len() as u32 * 2 + 2);
        write_wide(memory, block, units, true);
        block
    }

    pub(super) fn zeroed(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory, size: u32) -> u32 {
        let block = self.alloc(ctx, size);
        if block != 0 {
            let _ = memory.fill_bytes(block, 0, size.max(4) as usize);
        }
        block
    }

    pub(super) fn free(self, ctx: &ApiContext) {
        let shared = ctx.shared.borrow_mut();
        for block in self.0 {
            shared.heap.free(block);
        }
    }
}

/// A string argument (`LPCWSTR`) converted to an ANSI copy; resource and
/// atom names (`MAKEINTRESOURCE`) pass through.
pub(super) fn ansi_arg(ctx: &ApiContext, memory: &mut dyn GuestMemory, temps: &mut Temps, va: u32) -> u32 {
    if va < 0x10000 {
        return va;
    }
    let text = wide_to_ansi(&read_wstr(memory, va));
    temps.bytes(ctx, memory, &text)
}

/// A path argument (`LPCWSTR`) as a copy in UTF-8, OTW's form of a
/// path, which the A function the W one calls takes as it is (the call is
/// OTW's own: `crt::PathText`, #706). Not through the code page: a name
/// with a character it lacks is still that name.
pub(super) fn path_arg(ctx: &ApiContext, memory: &mut dyn GuestMemory, temps: &mut Temps, va: u32) -> u32 {
    if va < 0x10000 {
        return va;
    }
    let path = crate::win32::crt::wide_path(&read_wstr(memory, va));
    temps.bytes(ctx, memory, &path)
}
