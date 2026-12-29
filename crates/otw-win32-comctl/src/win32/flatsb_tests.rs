#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::{x64, x86, Sparse};

/// What Windows printed (`scripts/windows-oracle/flatsb1850.c` with common
/// controls 6, built for x86; x64 printed the same).
const WINDOWS: &str = include_str!("testdata/flatsb1850-windows.txt");

const HWND: u32 = 0x700;
const WS_VSCROLL: u32 = 0x0020_0000;
const WS_HSCROLL: u32 = 0x0010_0000;
const INFO: u32 = 0x300;
const OUT: u32 = 0x340;
const OUT2: u32 = 0x344;

fn api(ctx: &ApiContext, memory: &mut Sparse, dll: &str, name: &str, args: &[u32]) -> u32 {
    if memory.1 == 8 {
        let args = crate::kernel::syscall::Args::new(args.iter().map(|&a| u64::from(a)).collect(), true);
        let outcome = crate::win32::x64::call(ctx, memory, dll, &ImportName::ByName(name.into()), &args, 0);
        outcome.unwrap_or_else(|| panic!("{name} not handled")).value
    } else {
        crate::win32::nt6::testing::call32(ctx, memory, dll, name, args) as u32
    }
}

/// The probe's program, printing what it printed.
struct Probe {
    ctx: ApiContext,
    memory: Sparse,
    lines: Vec<String>,
}

impl Probe {
    fn new((ctx, memory): (ApiContext, Sparse)) -> Self {
        // CreateWindowExW(0, "STATIC", ..., WS_OVERLAPPEDWINDOW | WS_VSCROLL, 0, 0, 200, 200)
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
            hwnd: HWND,
            class: "STATIC".into(),
            style: 0x00CF_0000 | WS_VSCROLL,
            width: 200,
            height: 200,
            // A new window's scroll bars: 0..100.
            scroll: [(0, 100, 0, 0); 2],
            scroll_info: true,
            ..Default::default()
        });
        Self { ctx, memory, lines: vec!["window made".into()] }
    }

    fn call(&mut self, dll: &str, name: &str, args: &[u32]) -> u32 {
        api(&self.ctx, &mut self.memory, dll, name, args)
    }

    fn info(&mut self, values: [i32; 4]) {
        let _ = self.memory.write_u32(INFO, 28);
        let _ = self.memory.write_u32(INFO + 4, 0x17);
        for (i, v) in values.iter().enumerate() {
            let _ = self.memory.write_u32(INFO + 8 + 4 * i as u32, *v as u32);
        }
    }

    fn read(&mut self, at: u32) -> i32 {
        self.memory.read_u32(at).unwrap_or(0) as i32
    }

    /// `what`, then the window's standard vertical scroll bar.
    fn standard(&mut self, what: &str, ret: u32) {
        let err = self.call("KERNEL32.dll", "GetLastError", &[]);
        self.info([-7; 4]);
        let [min, max, page, pos] = if self.call("USER32.dll", "GetScrollInfo", &[HWND, 1, INFO]) != 0 {
            [self.read(INFO + 8), self.read(INFO + 12), self.read(INFO + 16), self.read(INFO + 20)]
        } else {
            [-1; 4]
        };
        let style = self.call("USER32.dll", "GetWindowLongW", &[HWND, (-16i32) as u32]) & (WS_VSCROLL | WS_HSCROLL);
        self.lines.push(format!("{what} -> ret={} err={err} | vert min={min} max={max} page={} pos={pos} style={style:08x}", ret as i32, page as u32));
    }

    fn one(&mut self, stage: &str, label: &str, name: &str, args: &[u32]) {
        self.call("KERNEL32.dll", "SetLastError", &[0]);
        let ret = self.call("COMCTL32.dll", name, args);
        self.standard(&format!("{stage} {label}"), ret);
    }

    fn prop(&mut self, stage: &str, label: &str, index: u32) {
        let _ = self.memory.write_u32(OUT, 0x5555);
        self.one(stage, label, "FlatSB_GetScrollProp", &[HWND, index, OUT]);
        let prop = self.read(OUT);
        self.lines.push(format!("  prop={prop}"));
    }

    fn calls(&mut self, stage: &str) {
        self.prop(stage, "FlatSB_GetScrollProp(WSB_PROP_VSTYLE)", 0x100);
        self.one(stage, "FlatSB_SetScrollProp(WSB_PROP_VSTYLE, FSB_FLAT_MODE, TRUE)", "FlatSB_SetScrollProp", &[HWND, 0x100, 2, 1]);
        self.prop(stage, "FlatSB_GetScrollProp(WSB_PROP_VSTYLE) again", 0x100);
        self.prop(stage, "FlatSB_GetScrollProp(WSB_PROP_CYVSCROLL)", 1);
        self.one(stage, "FlatSB_SetScrollProp(WSB_PROP_VBKGCOLOR, 0x123456, FALSE)", "FlatSB_SetScrollProp", &[HWND, 0x40, 0x12_3456, 0]);
        self.info([0, 100, 10, 20]);
        self.one(stage, "FlatSB_SetScrollInfo(SB_VERT, 0..100 page 10 pos 20)", "FlatSB_SetScrollInfo", &[HWND, 1, INFO, 0]);
        self.info([-9; 4]);
        self.one(stage, "FlatSB_GetScrollInfo(SB_VERT)", "FlatSB_GetScrollInfo", &[HWND, 1, INFO]);
        let shown = format!("  info min={} max={} page={} pos={}", self.read(INFO + 8), self.read(INFO + 12), self.read(INFO + 16) as u32, self.read(INFO + 20));
        self.lines.push(shown);
        self.one(stage, "FlatSB_SetScrollPos(SB_VERT, 30)", "FlatSB_SetScrollPos", &[HWND, 1, 30, 0]);
        self.one(stage, "FlatSB_GetScrollPos(SB_VERT)", "FlatSB_GetScrollPos", &[HWND, 1]);
        self.one(stage, "FlatSB_SetScrollRange(SB_VERT, 5, 50)", "FlatSB_SetScrollRange", &[HWND, 1, 5, 50, 0]);
        let _ = self.memory.write_u32(OUT, -9i32 as u32);
        let _ = self.memory.write_u32(OUT2, -9i32 as u32);
        self.one(stage, "FlatSB_GetScrollRange(SB_VERT)", "FlatSB_GetScrollRange", &[HWND, 1, OUT, OUT2]);
        let range = format!("  range {}..{}", self.read(OUT), self.read(OUT2));
        self.lines.push(range);
        self.one(stage, "FlatSB_EnableScrollBar(SB_VERT, ESB_DISABLE_BOTH)", "FlatSB_EnableScrollBar", &[HWND, 1, 3]);
        self.one(stage, "FlatSB_EnableScrollBar(SB_VERT, ESB_ENABLE_BOTH)", "FlatSB_EnableScrollBar", &[HWND, 1, 0]);
        self.one(stage, "FlatSB_ShowScrollBar(SB_VERT, FALSE)", "FlatSB_ShowScrollBar", &[HWND, 1, 0]);
        self.one(stage, "FlatSB_ShowScrollBar(SB_VERT, TRUE)", "FlatSB_ShowScrollBar", &[HWND, 1, 1]);
    }

    fn run(mut self) -> Vec<String> {
        self.calls("uninitialized");
        self.call("KERNEL32.dll", "SetLastError", &[0]);
        let ret = self.call("COMCTL32.dll", "InitializeFlatSB", &[HWND]);
        self.standard("InitializeFlatSB", ret);
        self.calls("initialized");
        self.call("KERNEL32.dll", "SetLastError", &[0]);
        let ret = self.call("COMCTL32.dll", "InitializeFlatSB", &[HWND]);
        self.standard("InitializeFlatSB again", ret);
        self.call("KERNEL32.dll", "SetLastError", &[0]);
        let ret = self.call("COMCTL32.dll", "UninitializeFlatSB", &[HWND]);
        let err = self.call("KERNEL32.dll", "GetLastError", &[]);
        self.lines.push(format!("UninitializeFlatSB -> ret=0x{ret:x} err={err}"));
        self.calls("uninitialized again");
        // A window that is gone.
        let gone = 0x7F0;
        for (name, args, shown) in [
            ("InitializeFlatSB", vec![gone], "InitializeFlatSB(destroyed) -> ret={} err={}"),
            ("FlatSB_SetScrollProp", vec![gone, 0x100, 2, 1], "FlatSB_SetScrollProp(destroyed) -> ret={} err={}"),
            ("UninitializeFlatSB", vec![gone], "UninitializeFlatSB(destroyed) -> ret=0x{} err={}"),
        ] {
            self.call("KERNEL32.dll", "SetLastError", &[0]);
            let ret = self.call("COMCTL32.dll", name, &args);
            let err = self.call("KERNEL32.dll", "GetLastError", &[]);
            self.lines.push(shown.replacen("{}", &format!("{ret:x}"), 1).replacen("{}", &err.to_string(), 1));
        }
        self.lines
    }
}

fn as_on_windows(made: (ApiContext, Sparse)) {
    let lines = Probe::new(made).run();
    let windows: Vec<&str> = WINDOWS.lines().collect();
    for (at, (ours, theirs)) in lines.iter().zip(&windows).enumerate() {
        assert_eq!(ours, theirs, "line {}", at + 1);
    }
    assert_eq!(lines.len(), windows.len());
}

#[test]
fn flat_scroll_bars_of_a_32_bit_program_are_as_on_windows() {
    as_on_windows(x86());
}

#[test]
fn flat_scroll_bars_of_a_64_bit_program_are_as_on_windows() {
    as_on_windows(x64());
}

#[test]
fn the_vcl_finds_each_of_them() {
    // The Delphi VCL imports these from COMCTL32 and calls them on every
    // scrolling window it makes.
    for name in [
        "InitializeFlatSB",
        "UninitializeFlatSB",
        "FlatSB_GetScrollInfo",
        "FlatSB_GetScrollPos",
        "FlatSB_SetScrollInfo",
        "FlatSB_SetScrollPos",
        "FlatSB_SetScrollProp",
        "FlatSB_GetScrollProp",
        "FlatSB_SetScrollRange",
        "FlatSB_GetScrollRange",
        "FlatSB_EnableScrollBar",
        "FlatSB_ShowScrollBar",
    ] {
        assert!(crate::win32::arg_count("comctl32.dll", &ImportName::ByName(name.into())).is_some(), "{name}");
    }
}
