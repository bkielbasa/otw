//! DefWindowProc's WM_PRINT against Windows Server 2025's
//! (`testdata/print2217-windows.txt`, print2217.c, run 51832522563): the
//! probe's window (120 x 90 with a one-pixel border, its client area 118 x
//! 88) noted each message its procedure got; a native comctl32's status
//! bar in Notepad++ is painted so (#2217).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::Sparse;

const ORACLE: &str = include_str!("../testdata/print2217-windows.txt");
const HWND: u32 = 0x40;
const PROC: u32 = 0x40_9000;

/// The program: its window procedure notes (message, wParam, lParam, the
/// DC's clip box) for WM_ERASEBKGND, WM_PRINTCLIENT and WM_NCPAINT.
struct Probe<'a> {
    ctx: &'a ApiContext,
    memory: Sparse,
    seen: Vec<(u32, u32, u32, (i32, i32, i32, i32))>,
}

impl GuestMemory for Probe<'_> {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        assert_eq!(func, PROC);
        let (msg, wparam, lparam) = (args[1], args[2], args[3]);
        if matches!(msg, 0x0014 | 0x0318 | 0x0085) {
            crate::win32::gdi::dispatch(self.ctx, &mut self.memory, &ImportName::ByName("GetClipBox".into()), &[wparam, 0x2000]);
            let r: Vec<i32> = (0..4).map(|i| self.memory.read_u32(0x2000 + 4 * i).unwrap() as i32).collect();
            self.seen.push((msg, wparam, lparam, (r[0], r[1], r[2], r[3])));
        }
        Some(u32::from(msg == 0x0014))
    }
}

/// The probe's blocks: (tag, flags, the top window's lines, ret).
fn cases() -> Vec<(String, u32, Vec<String>, u32)> {
    let mut cases = Vec::new();
    let mut lines = ORACLE.lines().peekable();
    while let Some(line) = lines.next() {
        let Some((tag, flags)) = line.split_once(" flags=") else { continue };
        let mut top = Vec::new();
        let mut ret = None;
        while let Some(next) = lines.peek().filter(|l| l.starts_with("  ")) {
            let next = next.trim().to_string();
            lines.next();
            if let Some(rest) = next.strip_prefix("ret=") {
                ret = Some(rest.split_whitespace().next().unwrap().parse().unwrap());
            } else if next.starts_with("top ") {
                top.push(next);
            }
        }
        cases.push((tag.to_string(), u32::from_str_radix(flags, 16).unwrap(), top, ret.unwrap()));
    }
    cases
}

#[test]
fn def_window_proc_wm_print_sends_what_windows_sends() {
    let cases = cases();
    assert_eq!(cases.len(), 13, "the probe's 11 visible and 2 hidden cases");
    for (tag, flags, top, ret) in cases {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
            hwnd: HWND,
            class: "print2217".into(),
            style: 0x8080_0000,
            wndproc: PROC,
            width: 120,
            height: 90,
            visible: tag == "visible",
            nc_override: Some((1, 1, 1, 1)),
            ..Default::default()
        });
        let mut probe = Probe { ctx: &ctx, memory: Sparse::new(4), seen: Vec::new() };
        let call = |probe: &mut Probe, name: &str, args: &[u32]| crate::win32::gdi::dispatch(&ctx, probe, &ImportName::ByName(name.into()), args).unwrap().value;
        let hdc = call(&mut probe, "CreateCompatibleDC", &[0]);
        let bitmap = call(&mut probe, "CreateCompatibleBitmap", &[hdc, 120, 90]);
        call(&mut probe, "SelectObject", &[hdc, bitmap]);
        assert_eq!(crate::win32::user::def_window_proc(&ctx, &mut probe, HWND, 0x0317, hdc, flags), ret, "{tag} {flags:#x}");
        let expected: Vec<(u32, u32, u32, (i32, i32, i32, i32))> = top
            .iter()
            .map(|l| {
                let msg = u32::from_str_radix(l.split("msg=").nth(1).unwrap().split_whitespace().next().unwrap(), 16).unwrap();
                let lparam = u32::from_str_radix(l.split("lparam=").nth(1).unwrap().split_whitespace().next().unwrap(), 16).unwrap();
                assert!(l.contains("dc==target=1 "), "{l}");
                let clip: Vec<i32> = l.split("clip=").nth(1).unwrap().split(',').map(|n| n.parse().unwrap()).collect();
                (msg, hdc, lparam, (clip[0], clip[1], clip[2], clip[3]))
            })
            .collect();
        assert_eq!(probe.seen, expected, "{tag} {flags:#x}");
        // The DC's clip box as it was after.
        call(&mut probe, "GetClipBox", &[hdc, 0x2100]);
        assert_eq!(probe.memory.read_u32(0x2108), Some(120), "{tag} {flags:#x}: the clip put back");
    }
}
