//! data2082.c's calls replayed against OTW's list box and combo box, in a
//! 32-bit and a 64-bit program, line for line against what Windows
//! printed (data2082, run 51792404655, #2082, #2075): an owner-drawn list
//! and combo box without LBS_HASSTRINGS keep their items' data whole
//! (0x123456789abcdef0 in a 64-bit program), LB_GETTEXT / CB_GETLBTEXT
//! copy its 4 or 8 bytes and answer their size, as LB_GETTEXTLEN /
//! CB_GETLBTEXTLEN do, LB_SETITEMDATA / CB_SETITEMDATA answer 1 and keep
//! 0xFFFFFFFF and -1 apart, WM_MEASUREITEM and WM_DRAWITEM carry the data,
//! and no call changes the last error. (The combo field's own
//! WM_DRAWITEM is left out until OTW sends it, #2187.)

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::tests::unicode_ctx;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::nt6::testing::{Calls, High, Sparse};
use crate::win32::{ApiContext, GuestMemory};

const X86: &str = include_str!("testdata/data2082-x86-windows.txt");
const X64: &str = include_str!("testdata/data2082-x64-windows.txt");

/// The parent's window procedure: the program's own.
const PARENT_PROC: u64 = 0x0040_1000;
const WM_DRAWITEM: u64 = 0x002B;
const WM_MEASUREITEM: u64 = 0x002C;

/// A program's memory that hands over the structures its parent's
/// WM_MEASUREITEM and WM_DRAWITEM pointed at: (the message, 64 bytes).
trait Parent: GuestMemory {
    fn take_drawn(&mut self) -> Vec<(u64, Vec<u8>)>;
}

impl Parent for High {
    fn take_drawn(&mut self) -> Vec<(u64, Vec<u8>)> {
        core::mem::take(&mut self.seen)
            .into_iter()
            .filter_map(|(_, args, bytes)| {
                let msg = *args.get(1)?;
                matches!(msg, WM_DRAWITEM | WM_MEASUREITEM).then_some((msg, bytes))
            })
            .collect()
    }
}

/// A 32-bit program's memory: [`Calls`]', the parent's structures peeked
/// at as it is called.
struct Low {
    calls: Calls,
    seen: Vec<(u64, Vec<u8>)>,
}

impl GuestMemory for Low {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.calls.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.calls.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.calls.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        4
    }
    fn map_region(&mut self, preferred: u32, size: u32) -> Option<u32> {
        self.calls.map_region(preferred, size)
    }
    fn call_guest_ex(&mut self, func: u32, args: &[u32], ebp: Option<u32>, ecx: Option<u32>) -> Option<u32> {
        if u64::from(func) == PARENT_PROC {
            if let (Some(&msg), Some(&at)) = (args.get(1), args.get(3)) {
                if matches!(u64::from(msg), WM_DRAWITEM | WM_MEASUREITEM) {
                    let bytes = self.calls.read_bytes(at, 64).unwrap_or_default();
                    self.seen.push((u64::from(msg), bytes));
                }
            }
        }
        self.calls.call_guest_ex(func, args, ebp, ecx)
    }
}

impl Parent for Low {
    fn take_drawn(&mut self) -> Vec<(u64, Vec<u8>)> {
        core::mem::take(&mut self.seen)
    }
}

/// `%#llx` as the probe prints it: 0 without its 0x.
fn hex(value: u64) -> String {
    if value == 0 {
        "0".into()
    } else {
        format!("{value:#x}")
    }
}

struct Run<'a, M: Parent> {
    ctx: ApiContext,
    m: &'a mut M,
    x64: bool,
    base: u64,
    logging: bool,
    lines: Vec<String>,
}

impl<M: Parent> Run<'_, M> {
    /// A USER32 call; its LRESULT as `(unsigned long long)` makes it
    /// (a 32-bit program's sign-extended).
    fn user32(&mut self, name: &str, args: &[u64]) -> u64 {
        let args: Vec<u64> = args.iter().map(|&a| if self.x64 { a } else { a & 0xFFFF_FFFF }).collect();
        let outcome = SystemCalls::call(&self.ctx, &mut *self.m, "USER32.dll", &ImportName::ByName(name.into()), &Args::new(args, self.x64), 0)
            .unwrap_or_else(|| panic!("{name} not handled"));
        let value = if self.x64 { outcome.wide.unwrap_or(u64::from(outcome.value)) } else { outcome.value as i32 as i64 as u64 };
        self.drawn();
        value
    }

    /// The parent's WM_MEASUREITEM and WM_DRAWITEM lines (while logging).
    fn drawn(&mut self) {
        for (msg, bytes) in self.m.take_drawn() {
            if !self.logging {
                continue;
            }
            let u32_at = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
            let u64_at = |at: usize| u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap());
            // (itemData: MEASUREITEMSTRUCT's at 20 / 24, DRAWITEMSTRUCT's
            // at 44 / 56.)
            let data = match (msg, self.x64) {
                (WM_MEASUREITEM, true) => u64_at(24),
                (WM_MEASUREITEM, false) => u64::from(u32_at(20)),
                (_, true) => u64_at(56),
                (_, false) => u64::from(u32_at(44)),
            };
            let kind = if msg == WM_MEASUREITEM { "measure" } else { "item" };
            self.lines.push(format!("draw-{kind} type={} item={} data={}", u32_at(0), u32_at(8) as i32, hex(data)));
        }
    }

    fn ask(&mut self, tag: &str, hwnd: u64, msg: u64, wparam: u64, lparam: u64) {
        // (A 64-bit thread's last error is in its TEB, LastErrorValue at
        // 0x68.)
        let teb_error = u64::from(self.m.current_tib()) + 0x68;
        self.ctx.shared.borrow_mut().last_error = 0xBEEF;
        if self.x64 {
            self.m.write_bytes_at(teb_error, &0xBEEFu32.to_le_bytes()).unwrap();
        }
        let result = self.user32("SendMessageW", &[hwnd, msg, wparam, lparam]);
        let error = if self.x64 {
            u32::from_le_bytes(self.m.read_bytes_at(teb_error, 4).unwrap().try_into().unwrap())
        } else {
            self.ctx.shared.borrow().last_error
        };
        self.lines.push(format!("{tag} -> {} le={error}", hex(result)));
    }

    fn text(&mut self, tag: &str, hwnd: u64, msg: u64) {
        let buffer = self.base + 0x100;
        self.m.write_bytes_at(buffer, &[0xAA; 16]).unwrap();
        self.ask(tag, hwnd, msg, 0, buffer);
        let bytes = self.m.read_bytes_at(buffer, 16).unwrap();
        let bytes: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        self.lines.push(format!("{tag} bytes={bytes}"));
    }

    fn create(&mut self, class: &str, style: u64, y: u64, id: u64) -> u64 {
        let name = self.base + 0xF000;
        let units: Vec<u8> = class.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        self.m.write_bytes_at(name, &units).unwrap();
        let empty = self.base + 0xF100;
        self.m.write_bytes_at(empty, &[0, 0]).unwrap();
        const WS_CHILD_VISIBLE: u64 = 0x5000_0000;
        let hwnd = self.user32("CreateWindowExW", &[0, name, empty, WS_CHILD_VISIBLE | style, 0, y, 200, 100, 0x20, id, 0, 0]);
        assert_ne!(hwnd, 0, "{class}");
        hwnd
    }

    fn paint(&mut self, hwnd: u64) {
        self.user32("InvalidateRect", &[hwnd, 0, 1]);
        self.logging = true;
        self.user32("UpdateWindow", &[hwnd]);
        self.logging = false;
    }

    /// data2082.c's main.
    fn main(&mut self) {
        self.lines.push(format!("pointer={}", if self.x64 { 8 } else { 4 }));
        // ((LPARAM)0x123456789ABCDEF0: a 32-bit program's low half.)
        let big = 0x1234_5678_9ABC_DEF0u64;
        self.logging = true;
        let lb = self.create("LISTBOX", 0x20, 0, 7);
        self.ask("lb-addstring", lb, 0x0180, 0, big);
        self.logging = false;
        self.ask("lb-getitemdata", lb, 0x0199, 0, 0);
        self.text("lb-gettext", lb, 0x0189);
        self.ask("lb-gettextlen", lb, 0x018A, 0, 0);
        self.ask("lb-setitemdata ffffffff", lb, 0x019A, 0, 0xFFFF_FFFF);
        self.ask("lb-getitemdata ffffffff", lb, 0x0199, 0, 0);
        self.ask("lb-setitemdata -1", lb, 0x019A, 0, u64::MAX);
        self.ask("lb-getitemdata -1", lb, 0x0199, 0, 0);
        self.ask("lb-setitemdata big", lb, 0x019A, 0, big);
        self.paint(lb);

        self.logging = true;
        let cb = self.create("COMBOBOX", 0x3 | 0x20, 120, 8);
        self.ask("cb-addstring", cb, 0x0143, 0, big);
        self.logging = false;
        self.ask("cb-getitemdata", cb, 0x0150, 0, 0);
        self.text("cb-getlbtext", cb, 0x0148);
        self.ask("cb-getlbtextlen", cb, 0x0149, 0, 0);
        self.ask("cb-setitemdata ffffffff", cb, 0x0151, 0, 0xFFFF_FFFF);
        self.ask("cb-getitemdata ffffffff", cb, 0x0150, 0, 0);
        self.ask("cb-setitemdata big", cb, 0x0151, 0, big);
        self.ask("cb-setcursel", cb, 0x014E, 0, 0);
        self.paint(cb);
        self.lines.push("exit=0".into());
    }
}

fn replay<M: Parent>(m: &mut M, x64: bool, expected: &str) {
    let ctx = unicode_ctx();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = x64;
        shared.gui.window_mut(0x20).unwrap().wndproc = PARENT_PROC as u32;
    }
    let base = if x64 { 0x8_0000_0000 } else { 0x2_0000 };
    let mut run = Run { ctx, m, x64, base, logging: false, lines: Vec::new() };
    run.main();
    // (The combo's field drawn by its parent, the last draw-item, is not
    // sent by OTW yet: #2187.)
    let field = if x64 { "draw-item type=3 item=0 data=0x123456789abcdef0" } else { "draw-item type=3 item=0 data=0x9abcdef0" };
    let expected: Vec<&str> = expected.lines().filter(|line| !line.starts_with('#') && *line != field).collect();
    assert!(!run.lines.iter().any(|line| line == field), "#2187 is done: replay the field's line");
    for (index, (got, want)) in run.lines.iter().zip(&expected).enumerate() {
        assert_eq!(got, want, "line {} (x64 {x64}); OTW's so far:\n{}", index + 1, run.lines[..=index].join("\n"));
    }
    assert_eq!(run.lines.len(), expected.len(), "(x64 {x64}) OTW's lines:\n{}", run.lines.join("\n"));
}

#[test]
fn a_32_bit_programs_list_and_combo_item_data_is_as_windows_keeps_it() {
    let mut m = Low { calls: Calls::new(Sparse::new(4)), seen: Vec::new() };
    replay(&mut m, false, X86);
}

#[test]
fn a_64_bit_programs_list_and_combo_item_data_is_as_windows_keeps_it() {
    let mut m = High::new();
    m.peeks.push((PARENT_PROC, 3, None, 64));
    replay(&mut m, true, X64);
}
