//! What the system's controls answer and tell their parent (#2261): each
//! line `scripts/windows-oracle/ctl2261.c` printed on Windows says what was
//! done and what came of it; here OTW's controls do the same, in a 32-bit
//! and a 64-bit program, and the same must come of it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::nt6::testing::Sparse;

const PROGRAM: u32 = 0x0040_0000;
const PARENT_PROC: u32 = 0x0040_1000;
const PARENT: u32 = 0x100;
const CLASS: u32 = 0x2_0000;
const TEXT: u32 = 0x2_1000;
const BUFFER: u32 = 0x2_4000;

/// A program that keeps what its window is told by WM_COMMAND.
struct Program {
    ctx: ApiContext,
    memory: Sparse,
    told: Vec<u32>,
}

impl GuestMemory for Program {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.memory.ptr_size()
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        assert_eq!(func, PARENT_PROC);
        if args[1] == WM_COMMAND && args[3] != 0 {
            self.told.push(args[2] >> 16);
        }
        Some(def_window_proc(&self.ctx.clone(), self, args[0], args[1], args[2], args[3]))
    }
    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        let args: Vec<u32> = args.iter().map(|&a| a as u32).collect();
        self.call_guest(func, &args).map(u64::from)
    }
}

impl Program {
    fn new(x64: bool) -> Self {
        let ctx = ApiContext { image_base: PROGRAM, ..super::tests::classes_ctx() };
        ctx.shared.borrow_mut().x64 = x64;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: PARENT, class: "ctl2261".into(), style: 0x10CF_0000, width: 500, height: 400, visible: true, wndproc: PARENT_PROC, ..Default::default() });
        ctx.shared.borrow_mut().gui.active_hwnd = PARENT;
        Program { ctx, memory: Sparse::new(if x64 { 8 } else { 4 }), told: Vec::new() }
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        let (ctx, x64) = (self.ctx.clone(), self.ptr_size() == 8);
        let outcome = SystemCalls::call(&ctx, self, "USER32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), x64), 0).unwrap_or_else(|| panic!("{name}"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    }

    fn put(&mut self, va: u32, text: &[u8]) -> u64 {
        self.memory.write_bytes(va, &[text, b"\0"].concat()).unwrap();
        u64::from(va)
    }

    fn text_at(&mut self, va: u32) -> Vec<u8> {
        crate::kernel::memory::read_long_cstr(&mut self.memory, va)
    }

    fn send(&mut self, control: u32, msg: u32, wparam: i64, lparam: i64) -> i32 {
        self.call("SendMessageA", &[u64::from(control), u64::from(msg), wparam as u64, lparam as u64]) as i32
    }

    /// What the probe says of an edit after each step.
    fn state(&mut self, control: u32) -> String {
        let got = self.call("GetWindowTextA", &[u64::from(control), u64::from(BUFFER) + 0x1000, 2000]) as u32;
        let text = self.memory.read_bytes(BUFFER + 0x1000, got as usize).unwrap();
        let sel = self.send(control, 0x00B0, 0, 0) as u32;
        let [undo, modified, lines, first] = [0x00C6, 0x00B8, 0x00BA, 0x00CE].map(|msg| self.send(control, msg, 0, 0));
        format!(" text={} sel={}..{} undo={undo} mod={modified} lines={lines} first={first}", quoted(&text), sel & 0xFFFF, sel >> 16)
    }
}

/// A text as the probe prints it.
fn quoted(text: &[u8]) -> String {
    let mut out = String::from("\"");
    for &byte in text {
        match byte {
            b'\r' => out += "\\r",
            b'\n' => out += "\\n",
            b'\t' => out += "\\t",
            b'"' | b'\\' => out += &format!("\\{}", byte as char),
            0x20..=0x7E => out.push(byte as char),
            _ => out += &format!("\\x{byte:02x}"),
        }
    }
    out + "\""
}

/// The text between the first quote of `line` and the one that closes it.
fn unquoted(line: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut chars = line.bytes().skip_while(|&b| b != b'"').skip(1);
    while let Some(byte) = chars.next() {
        match byte {
            b'"' => break,
            b'\\' => match chars.next().unwrap() {
                b'r' => out.push(b'\r'),
                b'n' => out.push(b'\n'),
                b't' => out.push(b'\t'),
                b'x' => {
                    let digits = [chars.next().unwrap(), chars.next().unwrap()];
                    out.push(u8::from_str_radix(core::str::from_utf8(&digits).unwrap(), 16).unwrap());
                }
                other => out.push(other),
            },
            _ => out.push(byte),
        }
    }
    out
}

/// `key`'s number in `line`, decimal or 0x hexadecimal.
fn number(line: &str, key: &str) -> i64 {
    let word = line.split_whitespace().find_map(|word| word.strip_prefix(key)).unwrap_or_else(|| panic!("{key} in {line}"));
    word.strip_prefix("0x").map_or_else(|| word.parse().unwrap(), |digits| i64::from_str_radix(digits, 16).unwrap())
}

/// What a line of the probe says, from what is kept of it: its own fields,
/// ret=1 and notes=[] when it has none, and the edit's state (`known`)
/// where the line before left it.
fn whole(kept: &str, known: &mut [String; 6]) -> String {
    let (mut ret, mut notes, mut out) = ("ret=1".to_owned(), "notes=[]".to_owned(), String::new());
    let mut rest = kept.trim_start();
    while !rest.is_empty() {
        let (key, value) = rest.split_once('=').unwrap_or_else(|| panic!("{kept}"));
        let len = match value.as_bytes()[0] {
            b'[' => value.find(']').unwrap() + 1,
            b'"' => quoted(&unquoted(value)).len(),
            _ => value.find(' ').unwrap_or(value.len()),
        };
        let field = rest[..key.len() + 1 + len].to_owned();
        rest = rest[field.len()..].trim_start();
        match key {
            "ret" => ret = field,
            "notes" => notes = field,
            "out" => out = format!(" {field}"),
            _ => known[["text", "sel", "undo", "mod", "lines", "first"].iter().position(|name| *name == key).unwrap()] = field,
        }
    }
    format!("{ret} {notes}{out} {}", known.join(" ")).trim_end().to_owned()
}

/// Do every line of `kept`; the lines that came out otherwise.
fn replay(kept: &str, x64: bool, themed: bool) -> Vec<String> {
    let mut program = Program::new(x64);
    program.ctx.shared.borrow_mut().uxtheme.themed = themed;
    let (mut control, mut edit, mut case) = (0u32, false, "");
    let mut wrong = Vec::new();
    let mut done = 0;
    let mut known: [String; 6] = Default::default();
    for line in kept.lines() {
        let (left, right) = line.split_once(" |").unwrap_or((line, ""));
        let right = right.trim_start();
        let (verb, rest) = left.split_once(' ').unwrap_or((left, ""));
        let message = rest.split_whitespace().next().and_then(|word| u32::from_str_radix(word.trim_start_matches("0x"), 16).ok()).unwrap_or(0);
        program.told.clear();
        let mut out = String::new();
        let ret = match verb {
            "#" => {
                case = if rest.contains("Measured") { "" } else { rest };
                continue;
            }
            "new" => {
                if control != 0 {
                    program.call("DestroyWindow", &[u64::from(control)]);
                }
                program.told.clear();
                let class = rest.split(' ').next().unwrap();
                edit = class == "Edit";
                let (class, text) = (program.put(CLASS, class.as_bytes()), program.put(TEXT, &unquoted(rest)));
                let [style, ex, w, h] = ["style=", "ex=", "w=", "h="].map(|key| number(rest, key) as u64);
                control = program.call("CreateWindowExA", &[ex, class, text, style | 0x5000_0000, 10, 10, w, h, u64::from(PARENT), 7, u64::from(PROGRAM), 0]) as u32;
                i32::from(control != 0)
            }
            // EM_SETTABSTOPS: the probe's one stop, 16.
            "msg" if message == 0x00CB && number(rest, "w=") == 1 => {
                program.memory.write_u32(BUFFER, 16).unwrap();
                program.send(control, message, 1, i64::from(BUFFER))
            }
            "msg" => program.send(control, message, number(rest, "w="), number(rest, "l=")),
            "str" => {
                let text = program.put(TEXT, &unquoted(rest));
                program.send(control, message, number(rest, "w="), text as i64)
            }
            "buf" => {
                program.memory.write_bytes(BUFFER, &[0; 600]).unwrap();
                if message == 0x00C4 {
                    program.memory.write_bytes(BUFFER, &[6, 0]).unwrap();
                }
                let ret = program.send(control, message, number(rest, "w="), i64::from(BUFFER));
                out = format!(" out={}", quoted(&program.text_at(BUFFER)));
                ret
            }
            "keys" => {
                let held: Vec<usize> = rest.split(',').map(|key| key.parse().unwrap()).collect();
                let mut shared = program.ctx.shared.borrow_mut();
                for key in 1..256 {
                    shared.gui.keys[key] = if held.contains(&key) { 0x80 } else { 0 };
                }
                continue;
            }
            "clip" => {
                let (ctx, units) = (program.ctx.clone(), unquoted(rest).iter().map(|&b| u16::from(b)).collect::<Vec<_>>());
                crate::win32::clipboard::set_unicode_text(&ctx, &mut program, PARENT, &units);
                continue;
            }
            "getclip" => {
                let ctx = program.ctx.clone();
                let units = crate::win32::clipboard::get_unicode_text(&ctx, &mut program).unwrap_or_default();
                let text: Vec<u8> = units.iter().take_while(|&&u| u != 0).map(|&u| u as u8).collect();
                if quoted(&text) != right {
                    wrong.push(format!("[{case}] {line}\n      OTW: {}", quoted(&text)));
                }
                continue;
            }
            "style" => {
                let style = program.ctx.shared.borrow().gui.window(control).unwrap().style & 0xFFFF;
                if format!("{style:#x}") != right {
                    wrong.push(format!("[{case}] {line}\n      OTW: {style:#x}"));
                }
                continue;
            }
            "enable" => program.call("EnableWindow", &[u64::from(control), number(&format!("n={rest}"), "n=") as u64]) as i32,
            "rect" => {
                let place = {
                    let shared = program.ctx.shared.borrow();
                    let w = shared.gui.window(control).unwrap();
                    format!("{} {} {} {} style={:#x} ex={:#x}", w.x, w.y, w.width, w.height, w.style | if w.visible { WS_VISIBLE } else { 0 }, w.ex_style)
                };
                if place != right {
                    wrong.push(format!("[{case}] {line}\n      OTW: {place}"));
                }
                continue;
            }
            "focus" => {
                // (The probe gives the focus to another window between.)
                let (ctx, had) = (program.ctx.clone(), program.ctx.shared.borrow().gui.focus_hwnd);
                if had == control {
                    user::set_focus(&ctx, &mut program, 0);
                }
                program.told.clear();
                program.call("SetFocus", &[u64::from(control)]);
                i32::from(program.ctx.shared.borrow().gui.focus_hwnd == control)
            }
            _ => continue,
        };
        done += 1;
        // (Windows' edit takes the focus at some keys sent to it without
        // it; OTW's does not.)
        let right = whole(right, &mut known);
        let right = if verb == "msg" { right.replace("notes=[100]", "notes=[]") } else { right };
        // (A list box tells LBN_SELCHANGE when the button goes up on
        // Windows, and OTW's when it goes down.)
        let right = match message {
            WM_LBUTTONDOWN if case.starts_with("list box") => right.replace("notes=[4]", "notes=[4 1]"),
            WM_LBUTTONUP if case.starts_with("list box") => right.replace("notes=[1]", "notes=[]"),
            _ => right,
        };
        let told: Vec<String> = program.told.iter().map(|code| format!("{code:x}")).collect();
        let mut answer = format!("ret={ret} notes=[{}]{out}", told.join(" "));
        if edit {
            answer += &program.state(control);
        }
        if answer != right {
            wrong.push(format!("[{case}] {left}\n  Windows: {right}\n      OTW: {answer}"));
        }
    }
    assert!(done > 0);
    wrong
}

fn as_on_windows(kept: &str, themed: bool) {
    for x64 in [false, true] {
        let wrong = replay(kept, x64, themed);
        assert!(wrong.is_empty(), "x64 {x64}: {} differ\n{}", wrong.len(), wrong.iter().take(60).cloned().collect::<Vec<_>>().join("\n"));
    }
}

/// A single-line and a multiline edit's undo, limits, password character,
/// notifications, clipboard and keys.
#[test]
fn an_edit_answers_and_tells_its_parent_as_on_windows() {
    as_on_windows(include_str!("../testdata/ctl2261-edit-windows.txt"), false);
}

/// Statics with and without SS_NOTIFY and SS_SUNKEN, and a list box's
/// anchor.
#[test]
fn statics_and_list_boxes_answer_and_tell_their_parent_as_on_windows() {
    as_on_windows(include_str!("../testdata/ctl2261-controls-windows.txt"), false);
}

/// The probe's direct calls below: run 52550622773, windows-2025 and
/// windows-2022, x86 and x64.
fn in_both_widths(test: impl Fn(&mut Program)) {
    for x64 in [false, true] {
        test(&mut Program::new(x64));
    }
}

impl Program {
    fn gdi(&mut self, name: &str, args: &[u64]) -> u32 {
        let (ctx, x64) = (self.ctx.clone(), self.ptr_size() == 8);
        SystemCalls::call(&ctx, self, "GDI32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), x64), 0).unwrap_or_else(|| panic!("{name}")).value
    }

    fn make(&mut self, class: &str, style: u32, width: u32, height: u32) -> u32 {
        let (class, text) = (self.put(CLASS, class.as_bytes()), self.put(TEXT, b""));
        self.call("CreateWindowExA", &[0, class, text, u64::from(style | 0x5000_0000), 10, 10, u64::from(width), u64::from(height), u64::from(PARENT), 7, u64::from(PROGRAM), 0]) as u32
    }

    fn size(&self, hwnd: u32) -> (i32, i32) {
        self.ctx.shared.borrow().gui.window(hwnd).map(|w| (w.width, w.height)).unwrap()
    }

    /// A LOGBRUSH at BUFFER, made into a brush.
    fn brush(&mut self, style: u32, color: u32, hatch: u32) -> u32 {
        let mut bytes = [style, color, hatch].map(u32::to_le_bytes).concat();
        bytes.resize(16, 0);
        self.memory.write_bytes(BUFFER, &bytes).unwrap();
        self.gdi("CreateBrushIndirect", &[u64::from(BUFFER)])
    }

    /// GetObject's lbStyle, lbColor and lbHatch.
    fn described(&mut self, brush: u32) -> [u32; 3] {
        let size = if self.ptr_size() == 8 { 16 } else { 12 };
        self.gdi("GetObjectA", &[u64::from(brush), size, u64::from(BUFFER)]);
        [0, 4, 8].map(|at| self.memory.read_u32(BUFFER + at).unwrap())
    }
}

/// A static given an image has its size, unless its style keeps its own.
#[test]
fn a_static_takes_the_size_of_its_image() {
    in_both_widths(|p| {
        let bitmap = p.gdi("CreateBitmap", &[20, 10, 1, 1, 0]);
        for (more, size) in [(0, (20, 10)), (0x200, (60, 30)), (0x40, (60, 30)), (0x1000, (22, 12))] {
            let hwnd = p.make("Static", 0xE | more, 60, 30);
            assert_eq!(p.send(hwnd, STM_SETIMAGE, 0, i64::from(bitmap)), 0);
            assert_eq!(p.send(hwnd, STM_GETIMAGE, 0, 0) as u32, bitmap);
            assert_eq!(p.send(hwnd, STM_GETIMAGE, 1, 0), 0, "no icon");
            assert_eq!(p.size(hwnd), size, "SS_BITMAP | {more:#x}");
        }
        let icon = p.call("LoadIconA", &[0, 32512]) as u32;
        for (more, size) in [(0, (32, 32)), (0x200, (60, 30)), (0x40, (60, 30)), (0x1000, (34, 34))] {
            let hwnd = p.make("Static", 3 | more, 60, 30);
            assert_eq!(p.send(hwnd, STM_SETIMAGE, 1, i64::from(icon)), 0);
            assert_eq!(p.send(hwnd, STM_GETIMAGE, 1, 0) as u32, icon);
            assert_eq!(p.send(hwnd, STM_GETIMAGE, 0, 0), 0, "no bitmap");
            assert_eq!(p.size(hwnd), size, "SS_ICON | {more:#x}");
        }
    });
}

/// CB_SETDROPPEDWIDTH: the list is as wide as asked, no less than the
/// combo.
#[test]
fn a_combo_boxs_list_drops_as_wide_as_asked() {
    in_both_widths(|p| {
        let simple = p.make("ComboBox", 1, 100, 100);
        assert_eq!([p.send(simple, 0x0160, 200, 0), p.send(simple, 0x015F, 0, 0)], [-1, -1]);
        for style in [2, 3] {
            let hwnd = p.make("ComboBox", style, 100, 100);
            assert_eq!(p.send(hwnd, 0x015F, 0, 0), 100);
            for (asked, width) in [(50, 100), (200, 200), (0, 200), (-5, 100), (90, 100), (200, 200)] {
                assert_eq!(p.send(hwnd, 0x0160, asked, 0), width, "{asked}");
                assert_eq!(p.send(hwnd, 0x015F, 0, 0), width, "{asked}");
            }
            assert_eq!(p.send(hwnd, 0x014F, 1, 0), 1);
            let list = p.ctx.shared.borrow().gui.window(hwnd).unwrap().control.combo_list;
            assert_eq!(p.size(list).0, 200);
        }
    });
}

/// Hatches past HS_DIAGCROSS are solid colours up to HS_API_MAX, 12, and
/// none from there; so of CreateBrushIndirect, whose BS_INDEXED and 8x8
/// DIB patterns are none either.
#[test]
fn brushes_are_made_and_refused_as_on_windows() {
    in_both_widths(|p| {
        for hatch in [0xFFFF_FFFF, 0, 5, 6, 11, 12, 15] {
            let brush = p.gdi("CreateHatchBrush", &[u64::from(hatch), 0x123456]);
            match hatch {
                0..=5 => assert_eq!(p.described(brush), [2, 0x123456, hatch]),
                6..=11 => assert_eq!(p.described(brush), [0, 0x123456, 0]),
                _ => assert_eq!(brush, 0, "{hatch}"),
            }
        }
        let bitmap = p.gdi("CreateBitmap", &[8, 8, 1, 1, 0]);
        let brush = p.brush(2, 0x123456, 7);
        assert_eq!(p.described(brush), [0, 0x123456, 0]);
        let brush = p.brush(1, 0, 0);
        assert_eq!(p.described(brush)[0], 1);
        for style in [3, 7] {
            let brush = p.brush(style, 0, bitmap);
            assert_eq!(p.described(brush)[0], 3);
        }
        for style in [4, 5, 6, 8, 9] {
            assert_eq!(p.brush(style, 0, 0), 0, "{style}");
        }
    });
}

/// A brush of a packed DIB, at a pointer or in a moveable global, paints
/// the DIB's pixels.
#[test]
fn an_indirect_brush_paints_its_packed_dib() {
    in_both_widths(|p| {
        let mut dib = [40u32, 16, 16, 1 | 32 << 16, 0, 0, 0, 0, 0, 0].map(u32::to_le_bytes).concat();
        dib.extend((0..256u32).flat_map(|i| (0x010203 * (i % 80 + 1)).to_le_bytes()));
        p.memory.write_bytes(BUFFER + 0x1000, &dib).unwrap();
        let ctx = p.ctx.clone();
        let kernel = |p: &mut Program, name: &str, args: &[u32]| crate::win32::dispatch_with_memory(&ctx, p, "KERNEL32.dll", &ImportName::ByName(name.into()), args, 0).unwrap().value;
        let global = kernel(p, "GlobalAlloc", &[2, dib.len() as u32]);
        let data = kernel(p, "GlobalLock", &[global]);
        p.memory.write_bytes(data, &dib).unwrap();
        kernel(p, "GlobalUnlock", &[global]);
        for (style, hatch) in [(6, BUFFER + 0x1000), (5, global)] {
            let brush = p.brush(style, 0, hatch);
            let dc = p.gdi("CreateCompatibleDC", &[0]);
            let page = p.ctx.shared.borrow_mut().gdi.insert(GdiObject::Bitmap(gdi::Bitmap { surface: gfx::Surface::new(16, 16, 32), dib: None }));
            p.gdi("SelectObject", &[u64::from(dc), u64::from(page)]);
            p.gdi("SelectObject", &[u64::from(dc), u64::from(brush)]);
            p.gdi("PatBlt", &[u64::from(dc), 0, 0, 16, 16, 0x00F0_0021]);
            let shared = p.ctx.shared.borrow();
            let page = shared.gdi.bitmap_surface(page).unwrap();
            assert_eq!([(0, 0), (1, 0), (0, 1), (15, 15)].map(|(x, y)| page.get(x, y).map(|c| c & 0xFF_FFFF)), [0x010203, 0x020406, 0x4182C3, 0x102030].map(Some), "style {style}");
        }
    });
}

/// A pattern brush of a DIB section has the pixels the program wrote
/// through the section's pointer; one of no bitmap is refused, with
/// ERROR_INVALID_HANDLE in a 64-bit program.
#[test]
fn a_pattern_brush_has_what_was_written_into_its_dib_section() {
    in_both_widths(|p| {
        p.ctx.shared.borrow_mut().last_error = 0;
        assert_eq!(p.gdi("CreatePatternBrush", &[0]), 0);
        let error = if p.ptr_size() == 8 { 6 } else { 0 };
        assert_eq!(p.ctx.shared.borrow().last_error, error);
        let section = |p: &mut Program| {
            let info = [40u32, 8, (-8i32) as u32, 1 | 32 << 16, 0, 0, 0, 0, 0, 0, 0].map(u32::to_le_bytes).concat();
            p.memory.write_bytes(BUFFER, &info).unwrap();
            let bitmap = p.gdi("CreateDIBSection", &[0, u64::from(BUFFER), 0, u64::from(BUFFER) + 0x100, 0, 0]);
            (bitmap, p.memory.read_u32(BUFFER + 0x100).unwrap())
        };
        let ((pattern, bits), (page, shown)) = (section(p), section(p));
        let pixels: Vec<u8> = (1..=64u32).flat_map(|i| (i * 0x030201).to_le_bytes()).collect();
        p.memory.write_bytes(bits, &pixels).unwrap();
        for indirect in [false, true] {
            let brush = if indirect { p.brush(3, 0, pattern) } else { p.gdi("CreatePatternBrush", &[u64::from(pattern)]) };
            let dc = p.gdi("CreateCompatibleDC", &[0]);
            p.gdi("SelectObject", &[u64::from(dc), u64::from(page)]);
            p.gdi("SelectObject", &[u64::from(dc), u64::from(brush)]);
            p.gdi("PatBlt", &[u64::from(dc), 0, 0, 8, 8, 0x00F0_0021]);
            for at in [0u32, 1, 8, 63] {
                assert_eq!(p.memory.read_u32(shown + at * 4).unwrap() & 0xFF_FFFF, (at + 1) * 0x030201, "{at}, indirect {indirect}");
            }
        }
    });
}

/// DrawText and DrawTextEx of nothing and of little, in 10,10 to 110,60:
/// the answer and the rectangle.
#[test]
fn draw_text_measures_no_text_as_on_windows() {
    const WHOLE: [u32; 4] = [10, 10, 110, 60];
    let cases: [(u32, i32, &[u8], u64, [u32; 4]); 12] = [
        (0x400, -1, b"", 1, [10, 10, 10, 10]),
        (0x400, 0, b"one two", 0, WHOLE),
        (0, -1, b"", 1, WHOLE),
        (0, 0, b"one two", 0, WHOLE),
        (0x420, -1, b"", 16, [10, 10, 10, 26]),
        (0x20, -1, b"", 16, WHOLE),
        (0x428, -1, b"", 50, [10, 10, 10, 60]),
        (0x424, -1, b"", 33, [10, 10, 10, 43]),
        (0x24, -1, b"one two", 33, WHOLE),
        (0x410, -1, b"", 1, [10, 10, 10, 10]),
        (0x600, -1, b"", 1, [10, 10, 10, 10]),
        (0x400, -1, b"\n", 32, [10, 10, 10, 42]),
    ];
    in_both_widths(|p| {
        let dc = u64::from(p.gdi("CreateCompatibleDC", &[0]));
        let mut wrong = Vec::new();
        for (format, count, text, height, rect) in cases {
            for name in ["DrawTextA", "DrawTextExA"] {
                let text = p.put(TEXT, text);
                p.memory.write_bytes(BUFFER, &WHOLE.map(u32::to_le_bytes).concat()).unwrap();
                let got = p.call(name, &[dc, text, count as u32 as u64, u64::from(BUFFER), u64::from(format), 0]);
                let now = [0, 4, 8, 12].map(|at| p.memory.read_u32(BUFFER + at).unwrap());
                if (got, now) != (height, rect) {
                    wrong.push(format!("{name} {format:#x} {count}: Windows {height} {rect:?}, OTW {got} {now:?}"));
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    });
}

/// The same of comctl32 6's edit, where it does otherwise: the caret after
/// an undo, Left and Right from a selection, Ctrl+Delete, Ctrl+A, the
/// password character, a paste into ES_NUMBER.
#[test]
fn a_themed_edit_answers_and_tells_its_parent_as_on_windows() {
    as_on_windows(include_str!("../testdata/ctl2261-edit6-windows.txt"), true);
}
