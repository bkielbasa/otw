//! A child in its WM_NCCREATE as `nccreate2797.c` measured it (#2797, run
//! 52552869268), as a 32-bit and as a 64-bit program: its parent's walks
//! do not find it yet, GetParent and IsChild do; from its WM_CREATE on all
//! of them do. WinMerge's splitter changes its parent's frame there, and
//! the parent lays out the children it finds.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
mod user_test_env {
    #![allow(unused_imports)]
    pub use crate::kernel::pe::ImportName;
    pub use crate::win32::gdi::{read_rect, sys_color, DcTarget, SYSBRUSH_BASE};
    pub use crate::win32::gfx::{Rect, Region, Rgb, Surface, Target};
    pub use crate::win32::user::*;
    pub use crate::win32::{caret, read_cstr, ApiContext, ApiOutcome, GuestClass, GuestHook, GuestMemory, GuestMessage, GuestTimer, GuestWindow, GuiState, RawInput, SharedState};
}
#[allow(unused_imports)]
use user_test_env::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::nt6::testing::Sparse;
use crate::win32::x64::{View, WNDCLASS};

const PROC: u32 = 0x40_9000;
const ENUM: u32 = 0x40_A000;
const CLASS: u32 = 0x3000;
const CHILD: u32 = 0x3100;
const PARENT: u32 = 0x3200;
const ID: u32 = 77;

struct Probe<'a> {
    ctx: &'a ApiContext,
    memory: Sparse,
    parent: u32,
    child: u32,
    enumerated: Vec<u32>,
    /// The parent makes the child in its WM_CREATE.
    early: bool,
    trail: Vec<String>,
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
    fn ptr_size(&self) -> u32 {
        self.memory.ptr_size()
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        if func == ENUM {
            self.enumerated.push(args[0]);
            return Some(1);
        }
        assert_eq!(func, PROC);
        let (hwnd, msg, wparam, lparam) = (args[0], args[1], args[2], args[3]);
        let is_child = self.api("GetWindowLongA", &[hwnd, GWL_STYLE]) & WS_CHILD != 0;
        match msg {
            WM_NCCREATE if is_child => {
                self.child = hwnd;
                self.look("nccreate");
                let parent = self.parent;
                self.api("SetWindowLongA", &[parent, GWL_EXSTYLE, 0]);
                self.api("SetWindowPos", &[parent, 0, 0, 0, 0, 0, 0x37]);
            }
            WM_CREATE if is_child => self.look("create"),
            WM_SIZE if is_child => self.trail.push(format!("child sized {}", lparam != 0)),
            WM_NCCREATE => self.parent = hwnd,
            WM_CREATE if self.early => self.make_child(),
            WM_SIZE => {
                let first = self.api("GetTopWindow", &[hwnd]);
                self.trail.push(format!("parent lays out {}", self.name(first)));
                if first != 0 {
                    self.api("SetWindowPos", &[first, 0, 0, 0, lparam & 0xFFFF, lparam >> 16, 0x14]);
                }
            }
            _ => {}
        }
        let ctx = self.ctx;
        Some(def_window_proc(ctx, self, hwnd, msg, wparam, lparam))
    }
}

const GWL_STYLE: u32 = -16i32 as u32;
const GWL_EXSTYLE: u32 = -20i32 as u32;

impl Probe<'_> {
    fn name(&self, hwnd: u32) -> &'static str {
        match hwnd {
            0 => "none",
            _ if hwnd == self.child => "child",
            _ if hwnd == self.parent => "parent",
            _ => "other",
        }
    }

    fn api(&mut self, name: &str, args: &[u32]) -> u32 {
        let (ctx, import) = (self.ctx, ImportName::ByName(name.into()));
        let outcome = if self.memory.ptr_size() == 8 {
            SystemCalls::call(ctx, self, "USER32.dll", &import, &Args::new(args.iter().map(|&a| u64::from(a)).collect(), true), 0)
        } else {
            crate::win32::dispatch_with_memory(ctx, self, "USER32.dll", &import, args, 0)
        };
        outcome.unwrap_or_else(|| panic!("{name}")).value
    }

    /// The probe's line of what the walks find.
    fn look(&mut self, when: &str) {
        let (parent, child) = (self.parent, self.child);
        self.enumerated.clear();
        self.api("EnumChildWindows", &[parent, ENUM, 0]);
        let enumerated = self.enumerated.contains(&child);
        let found = [
            ("GetTopWindow", vec![parent]),
            ("GetWindow", vec![parent, 5]),
            ("FindWindowExA", vec![parent, 0, CHILD, 0]),
            ("GetDlgItem", vec![parent, ID]),
            ("GetParent", vec![child]),
        ]
        .map(|(call, args)| {
            let hwnd = self.api(call, &args);
            self.name(hwnd)
        });
        let is_child = self.api("IsChild", &[parent, child]);
        self.trail.push(format!("{when} {} enum {enumerated} ischild {is_child}", found.join(" ")));
    }

    fn make_child(&mut self) {
        let parent = self.parent;
        let made = self.api("CreateWindowExA", &[0, CHILD, 0, WS_CHILD | WS_VISIBLE, 0, 0, 0, 0, parent, ID, 0, 0]);
        assert_ne!(made, 0);
        self.look("made");
    }
}

fn run(ptr_size: u32, early: bool) -> Vec<String> {
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        (shared.x64, shared.gui.screen) = (ptr_size == 8, (1024, 768));
    }
    let mut p = Probe { ctx: &ctx, memory: Sparse::new(ptr_size), parent: 0, child: 0, enumerated: Vec::new(), early, trail: Vec::new() };
    for (at, name) in [(CHILD, b"probe child\0".as_slice()), (PARENT, b"probe parent\0")] {
        p.memory.write_bytes(at, name).unwrap();
        let class = View::new(&p.memory, &WNDCLASS, CLASS);
        class.set(&mut p, 1, PROC);
        class.set(&mut p, 9, at);
        assert_ne!(p.api("RegisterClassA", &[CLASS]), 0);
    }
    assert_ne!(p.api("CreateWindowExA", &[0x200, PARENT, 0, WS_POPUP, 10, 10, 300, 200, 0, 0, 0, 0]), 0);
    if !early {
        p.trail.clear();
        p.make_child();
    }
    p.trail
}

const NOT_YET: &str = "nccreate none none none none parent enum false ischild 1";
const THERE: &str = "child child child child parent enum true ischild 1";

#[test]
fn a_child_in_its_nccreate_is_not_among_its_parents_children() {
    for ptr_size in [4, 8] {
        let late = run(ptr_size, false);
        let there = [format!("create {THERE}"), format!("made {THERE}")];
        assert_eq!(late, [NOT_YET, "parent lays out none", &there[0], "child sized false", &there[1]], "{ptr_size}");
    }
}

/// WinMerge's order: the child made in its parent's WM_CREATE gets its
/// size from the parent's own first WM_SIZE, not in its WM_NCCREATE.
#[test]
fn a_child_made_in_its_parents_create_is_laid_out_once_it_is_made() {
    for ptr_size in [4, 8] {
        let early = run(ptr_size, true);
        let there = [format!("create {THERE}"), format!("made {THERE}")];
        let expected = [NOT_YET, "parent lays out none", &there[0], "child sized false", &there[1], "parent lays out child", "child sized true"];
        assert_eq!(early, expected, "{ptr_size}");
    }
}
