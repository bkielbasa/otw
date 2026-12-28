//! The rich edit control as a plain edit with RTF streams.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
#[allow(unused_imports)]
use crate::win32::GuestMemoryAt;

/// The rich edit control (RICHED32's `RICHEDIT` class) as a plain edit
/// control: text streamed in (plain or RTF) shows as plain text, and
/// formatting requests are accepted without effect.
pub(crate) fn rich_edit_proc(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    msg: u32,
    wparam: u32,
    lparam: u32,
) -> u32 {
    const EM_EXGETSEL: u32 = 0x434;
    const EM_STREAMIN: u32 = 0x449;
    const EM_SETBKGNDCOLOR: u32 = 0x443;
    // (A CHARRANGE or POINTL pointer whole: a 64-bit program's may be
    // above 4 GiB, #2082.)
    let (wide_w, wide_l) = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam);
    match msg {
        EM_STREAMIN => {
            // EDITSTREAM { DWORD_PTR cookie, DWORD error, callback(cookie,
            // buffer, size, &read) }, packed to 4 bytes as richedit.h has
            // it: a 64-bit program's callback at 12, not 16 (20 bytes in
            // all, run 51533913322; Git for Windows' setup jumped to
            // garbage, #1865). Cookie and callback whole (#280).
            // (At its whole address, Round 20 of #2028.)
            let (cookie, callback) = edit_stream(memory, wide_l);
            let x64 = memory.ptr_size() == 8;
            let buffer = ctx.shared.borrow_mut().heap.alloc(4096 + 4).unwrap_or(0);
            let read_va = buffer + 4096;
            let mut data = Vec::new();
            for _ in 0..4096 {
                let _ = memory.write_u32(read_va, 0);
                let status = if x64 {
                    memory.call_guest_at(callback, &[cookie, u64::from(buffer), 4096, u64::from(read_va)]).map_or(1, |status| status as u32)
                } else {
                    memory.call_guest(callback as u32, &[cookie as u32, buffer, 4096, read_va]).unwrap_or(1)
                };
                let read = memory.read_u32(read_va).unwrap_or(0).min(4096);
                if status != 0 || read == 0 {
                    break;
                }
                data.extend(memory.read_bytes(buffer, read as usize).unwrap_or_default());
            }
            ctx.shared.borrow_mut().heap.free(buffer);
            let text = streamed_text(wparam, data);
            let copy = ctx.shared.borrow_mut().heap.alloc(text.len() as u32 + 1).unwrap_or(0);
            let _ = memory.write_bytes(copy, &[text.as_slice(), &[0]].concat());
            edit_proc(ctx, memory, hwnd, WM_SETTEXT, 0, copy);
            ctx.shared.borrow_mut().heap.free(copy);
            text.len() as u32
        }
        EM_EXGETSEL => {
            if wide_l != 0 {
                let _ = memory.write_bytes_at(wide_l, &[0; 8]);
            }
            0
        }
        // A rich edit's EM_POSFROMCHAR (POINTL* in wParam, the index in
        // lParam; the end of the text has a place too) and EM_CHARFROMPOS
        // (POINTL* in lParam, the index returned).
        0x00D6 => {
            let at = {
                let shared = ctx.shared.borrow();
                shared.gui.window(hwnd).map(|w| EditLayout::of(&shared, w).position(lparam as usize))
            };
            if let (Some((x, y)), true) = (at, wide_w != 0) {
                let _ = memory.write_bytes_at(wide_w, &[x.to_le_bytes(), y.to_le_bytes()].concat());
            }
            0
        }
        0x00D7 => {
            let point = memory.read_bytes_at(wide_l, 8).unwrap_or_default();
            let coordinate = |at: usize| point.get(at..at + 4).map_or(0, |b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]));
            let shared = ctx.shared.borrow();
            shared.gui.window(hwnd).map_or(0, |w| EditLayout::of(&shared, w).hit(coordinate(0), coordinate(4)).0 as u32)
        }
        EM_SETBKGNDCOLOR => {
            // wparam != 0: back to the system window colour.
            let color = (wparam == 0).then(|| gfx::colorref_to_rgb(lparam));
            let previous = ctx.shared.borrow_mut().gui.window_mut(hwnd).map(|w| {
                let previous = rich_background(w).unwrap_or_else(|| sys_color(5));
                w.props.retain(|(name, _)| name != RICH_BACKGROUND);
                if let Some(color) = color {
                    w.props.push((RICH_BACKGROUND.into(), color));
                }
                previous
            });
            redraw(ctx, hwnd);
            gfx::rgb_to_colorref(previous.unwrap_or_else(|| sys_color(5)))
        }
        // Rich edit messages (formatting, events, options, targets).
        0x435..=0x45F => match msg {
            0x444 | 0x448 => 1, // EM_SETCHARFORMAT, EM_SETTARGETDEVICE
            _ => 0,
        },
        // Typed once whatever its repeat count, unlike an edit's
        // (windows-oracle altmenu2286.c, RichEdit20A and RICHEDIT50W, #2287).
        WM_CHAR => edit_proc(ctx, memory, hwnd, msg, wparam, lparam & 0xFFFF_0000 | 1),
        _ => edit_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

/// An EDITSTREAM's cookie and callback, whole: pointer-sized each, the
/// callback after the cookie and the 32-bit error with no padding. At its
/// whole address: a 64-bit program's may be above 4 GiB (Round 20 of
/// #2028).
pub(crate) fn edit_stream(memory: &mut dyn GuestMemory, at: u64) -> (u64, u64) {
    let p = u64::from(memory.ptr_size());
    let read = |memory: &mut dyn GuestMemory, va: u64| {
        let bytes = memory.read_bytes_at(va, p as usize).unwrap_or_default();
        bytes.iter().rev().fold(0u64, |value, &b| value << 8 | u64::from(b))
    };
    (read(memory, at), read(memory, at + p + 4))
}

/// The window property holding a rich edit control's EM_SETBKGNDCOLOR.
const RICH_BACKGROUND: &str = "OTW_RichBackground";

/// The background colour a rich edit control was given, if any.
pub(super) fn rich_background(w: &crate::win32::GuestWindow) -> Option<gfx::Rgb> {
    w.props.iter().find(|(name, _)| name == RICH_BACKGROUND).map(|(_, color)| *color)
}

/// The text an EM_STREAMIN gave a rich edit control, as the control's ANSI
/// text: RTF reduced to its words, and UTF-16 (SF_UNICODE, or a
/// byte-order mark) converted.
pub(super) fn streamed_text(format: u32, data: Vec<u8>) -> Vec<u8> {
    const SF_RTF: u32 = 2;
    const SF_UNICODE: u32 = 0x10;
    if format & SF_RTF != 0 || data.starts_with(b"{\\rtf") {
        return rtf_text(&data);
    }
    let bom = data.starts_with(&[0xFF, 0xFE]);
    if format & SF_UNICODE == 0 && !bom {
        return data;
    }
    let units: Vec<u16> = data[if bom { 2 } else { 0 }..]
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    let text = crate::win32::unicode::wide_to_ansi(&units);
    if text.starts_with(b"{\\rtf") {
        rtf_text(&text)
    } else {
        text
    }
}

/// The text of an RTF document: control words dropped (`\par` and
/// `\line` as line breaks, `\tab`, `\'hh` characters), and the font,
/// colour and style tables and `{\* ...}` destinations skipped.
pub fn rtf_text(rtf: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut skip_depth: Option<usize> = None;
    let mut depth = 0usize;
    let mut i = 0;
    while i < rtf.len() {
        let byte = rtf[i];
        match byte {
            b'{' => {
                depth += 1;
                i += 1;
                if skip_depth.is_none() {
                    let rest = &rtf[i..];
                    let skipped = [b"\\*".as_slice(), b"\\fonttbl", b"\\colortbl", b"\\stylesheet", b"\\info", b"\\pict"];
                    if skipped.iter().any(|word| rest.starts_with(word)) {
                        skip_depth = Some(depth);
                    }
                }
            }
            b'}' => {
                if skip_depth == Some(depth) {
                    skip_depth = None;
                }
                depth = depth.saturating_sub(1);
                i += 1;
            }
            b'\\' => {
                i += 1;
                let Some(&next) = rtf.get(i) else { break };
                if !next.is_ascii_alphabetic() {
                    i += 1;
                    if skip_depth.is_some() {
                        continue;
                    }
                    match next {
                        b'\'' => {
                            let hex = rtf.get(i..i + 2).and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
                            if let Some(value) = hex {
                                out.push(value);
                            }
                            i += 2;
                        }
                        b'\\' | b'{' | b'}' => out.push(next),
                        b'~' => out.push(b' '),
                        _ => {}
                    }
                    continue;
                }
                let start = i;
                while rtf.get(i).is_some_and(u8::is_ascii_alphabetic) {
                    i += 1;
                }
                let word = &rtf[start..i];
                if rtf.get(i) == Some(&b'-') {
                    i += 1;
                }
                while rtf.get(i).is_some_and(u8::is_ascii_digit) {
                    i += 1;
                }
                if rtf.get(i) == Some(&b' ') {
                    i += 1;
                }
                if skip_depth.is_some() {
                    continue;
                }
                match word {
                    b"par" | b"line" => out.extend_from_slice(b"\r\n"),
                    b"tab" => out.push(b'\t'),
                    _ => {}
                }
            }
            b'\r' | b'\n' => i += 1,
            _ => {
                if skip_depth.is_none() {
                    out.push(byte);
                }
                i += 1;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    /// What Windows printed of EDITSTREAM (`scripts/windows-oracle/es1865.c`,
    /// x86 then x64, run 51533913322).
    const WINDOWS: &str = include_str!("../testdata/es1865-windows.txt");

    /// The cookie and callback found where Windows' richedit.h has them,
    /// in a 32-bit and a 64-bit program (#1865).
    #[test]
    fn an_edit_streams_callback_is_where_richedit_h_packs_it() {
        let mut seen = 0;
        for line in WINDOWS.lines().filter(|line| line.starts_with("pointer ")) {
            let words: Vec<&str> = line.split(' ').collect();
            let number = |name: &str| words[words.iter().position(|w| *w == name).unwrap() + 1].parse::<u32>().unwrap();
            let (pointer, callback_at) = (number("pointer"), number("pfnCallback"));
            assert_eq!(number("dwError"), pointer, "the error after the cookie");
            let mut memory = crate::win32::nt6::testing::Sparse::new(pointer);
            let (cookie, callback): (u64, u64) = if pointer == 8 { (0x1_0000_1234, 0x1_0040_1000) } else { (0x1234, 0x0040_1000) };
            let at = 0x7000;
            let _ = memory.write_bytes(at, &[0xEE; 32]);
            let _ = memory.write_bytes(at, &cookie.to_le_bytes()[..pointer as usize]);
            let _ = memory.write_bytes(at + callback_at, &callback.to_le_bytes()[..pointer as usize]);
            assert_eq!(edit_stream(&mut memory, u64::from(at)), (cookie, callback), "{line}");
            seen += 1;
        }
        assert_eq!(seen, 2);
    }
}
