//! The rich edit control as a plain edit with RTF streams.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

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
    match msg {
        EM_STREAMIN => {
            // EDITSTREAM { cookie, error, callback(cookie, buffer, size,
            // &read) }, in the process's layout: a 64-bit program's cookie
            // and callback are whole (#280).
            let view = crate::win32::x64::View::new(memory, &crate::win32::x64::EDITSTREAM, lparam);
            let cookie = view.get(memory, 0);
            let callback = view.get(memory, 2);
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
            let _ = memory.write_bytes(lparam, &[0; 8]);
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
            if let (Some((x, y)), true) = (at, wparam != 0) {
                let _ = memory.write_bytes(wparam, &[x.to_le_bytes(), y.to_le_bytes()].concat());
            }
            0
        }
        0x00D7 => {
            let point = memory.read_bytes(lparam, 8).unwrap_or_default();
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
        _ => edit_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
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
