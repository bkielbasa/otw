//! An owner-drawn combo box's field against Windows' answers to
//! `scripts/windows-oracle/combo2187.c` (#2187, run 51801262458, the x86
//! program's: testdata/combo2187-windows.txt; the x64 one's differ only in
//! the width of itemData). Each round does here what the probe did there
//! (a combo box 150 x 200 of the probe's window, three items, item 1's
//! data 0x9ABCDEF0) and compares the WM_DRAWITEMs its window got in each
//! step, with the DC's colours, mode and clip box.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::combo_field::{field_rect, field_state};
use super::*;
use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("testdata/combo2187-windows.txt");

/// combo_tests' window and its procedure.
const TOP: u32 = 0x110;
const TOP_PROC: u32 = 0x40_9000;
const TEXT: u32 = 0x2_0000;
const CLIP: u32 = 0x2_0100;

/// The probe's window: it answers WM_MEASUREITEM `field` for item -1 and
/// 16 for the others, and prints each WM_DRAWITEM as the probe does.
struct Parent<'a> {
    ctx: &'a ApiContext,
    memory: Sparse,
    log: Vec<String>,
    field: u32,
    combo: u32,
}

impl Parent<'_> {
    fn gdi(&mut self, name: &str, args: &[u32]) -> u32 {
        let ctx = self.ctx;
        crate::win32::dispatch_with_memory(ctx, self, "GDI32.dll", &ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value)
    }

    fn user32(&mut self, name: &str, args: &[u32]) -> u32 {
        let ctx = self.ctx;
        crate::win32::dispatch_with_memory(ctx, self, "USER32.dll", &ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value)
    }

    /// A message to the combo box.
    fn to_combo(&mut self, msg: u32, wparam: u32, lparam: u32) -> u32 {
        let (ctx, combo) = (self.ctx, self.combo);
        send(ctx, self, combo, msg, wparam, lparam)
    }

    /// The probe's `update`: the window and the combo box painted.
    fn update(&mut self) {
        self.user32("UpdateWindow", &[TOP]);
        let combo = self.combo;
        self.user32("UpdateWindow", &[combo]);
    }
}

impl GuestMemory for Parent<'_> {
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
        let (hwnd, msg, wparam, lparam) = (args[0], args[1], args[2], args[3]);
        assert_eq!(func, TOP_PROC, "a call to {func:#x}");
        let ctx = self.ctx;
        let field = |memory: &mut Sparse, at: u32| memory.read_u32(lparam + at).unwrap_or(0);
        if msg == 0x002C {
            let item = field(&mut self.memory, 8) as i32;
            self.memory.write_u32(lparam + 16, if item == -1 { self.field } else { 16 });
            return Some(1);
        }
        if msg == 0x002B {
            let f: Vec<u32> = (0..12).map(|i| field(&mut self.memory, i * 4)).collect();
            let hdc = f[6];
            let (text, bk, mode) = (self.gdi("GetTextColor", &[hdc]), self.gdi("GetBkColor", &[hdc]), self.gdi("GetBkMode", &[hdc]));
            let region = self.gdi("GetClipBox", &[hdc, CLIP]);
            let clip: Vec<i32> = (0..4).map(|i| self.memory.read_u32(CLIP + i * 4).unwrap_or(0) as i32).collect();
            self.log.push(format!(
                "WM_DRAWITEM wParam {wparam} type {} id {} item {} action {:x} state {:x} combo {} rc {} {} {} {} data {:x} text {text:06x} bk {bk:06x} mode {mode} clip {region} {} {} {} {}",
                f[0], f[1], f[2] as i32, f[3], f[4], (f[5] == self.combo) as u32, f[7] as i32, f[8] as i32, f[9] as i32, f[10] as i32, f[11], clip[0], clip[1], clip[2], clip[3]
            ));
            return Some(1);
        }
        Some(def_window_proc(ctx, self, hwnd, msg, wparam, lparam))
    }
}

/// The lines under the probe's round `round` ("STYLE, field N:"), step
/// `step` ("  step:"): those of WM_DRAWITEM.
fn windows_drew(round: &str, step: &str) -> Vec<String> {
    let lines: Vec<&str> = WINDOWS.lines().skip_while(|line| *line != round).skip(1).take_while(|line| line.starts_with("  ")).collect();
    let heading = format!("  {step}:");
    let at = lines.iter().position(|line| *line == heading).unwrap_or_else(|| panic!("no step {step} in {round}"));
    // (The runner's COLOR_HIGHLIGHT, 0078D4, is not OTW's.)
    let highlight = format!("bk {:06x}", gfx::rgb_to_colorref(sys_color(13)));
    lines[at + 1..].iter().take_while(|line| line.starts_with("    ")).map(|line| line.trim()).filter(|line| line.starts_with("WM_DRAWITEM")).map(|line| line.replace("bk d47800", &highlight)).collect()
}

/// The probe's round of a combo box of `style` whose field the window
/// measures `field` high, step by step.
fn replay(heading: &str, style: u32, field: u32) -> usize {
    let ctx = super::combo_tests::context();
    let mut parent = Parent { ctx: &ctx, memory: Sparse::new(4), log: Vec::new(), field, combo: 0 };
    let button = user::create_window(&ctx, &mut parent, CreateParams { class: "Button".into(), style: WS_CHILD | WS_VISIBLE, x: 200, y: 40, width: 80, height: 24, parent: TOP, menu: 1, ..Default::default() });
    let params = CreateParams { class: "ComboBox".into(), style: WS_CHILD | WS_VISIBLE | style, x: 10, y: 40, width: 150, height: 200, parent: TOP, menu: 42, ..Default::default() };
    let combo = user::create_window(&ctx, &mut parent, params);
    assert_ne!(combo, 0);
    parent.combo = combo;
    for (i, text) in ["Red", "Green", "Blue"].into_iter().enumerate() {
        if style & 0x200 != 0 {
            parent.memory.write_bytes(TEXT, &[text.as_bytes(), b"\0"].concat());
            send(&ctx, &mut parent, combo, 0x0143, 0, TEXT);
        } else {
            send(&ctx, &mut parent, combo, 0x0143, 0, 0x1110 + i as u32);
        }
    }
    send(&ctx, &mut parent, combo, 0x0151, 1, 0x9ABC_DEF0);
    let round = format!("{heading}, field {field}:");
    let mut checked = 0;
    let mut step = |parent: &mut Parent<'_>, name: &str, action: &dyn Fn(&mut Parent<'_>)| {
        parent.log.clear();
        action(parent);
        parent.update();
        assert_eq!(std::mem::take(&mut parent.log), windows_drew(&round, name), "{round} {name}");
        checked += 1;
    };
    step(&mut parent, "paint", &|_| {});
    step(&mut parent, "setcursel1", &|p| {
        p.to_combo(0x014E, 1, 0);
    });
    step(&mut parent, "focus", &|p| {
        let combo = p.combo;
        p.user32("SetFocus", &[combo]);
    });
    step(&mut parent, "keydown", &|p| {
        p.to_combo(WM_KEYDOWN, 0x28, 0x0050_0001);
    });
    step(&mut parent, "blur", &|p| {
        p.user32("SetFocus", &[button]);
    });
    step(&mut parent, "disabled", &|p| {
        let combo = p.combo;
        p.user32("EnableWindow", &[combo, 0]);
    });
    step(&mut parent, "enabled", &|p| {
        let combo = p.combo;
        p.user32("EnableWindow", &[combo, 1]);
    });
    step(&mut parent, "setcursel-1", &|p| {
        p.to_combo(0x014E, u32::MAX, 0);
    });
    step(&mut parent, "invalidate", &|p| {
        p.to_combo(0x014E, 0, 0);
        p.update();
        let combo = p.combo;
        p.user32("InvalidateRect", &[combo, 0, 1]);
    });
    checked
}

/// Each WM_DRAWITEM of the field as Windows sends it: on every paint,
/// itemID the selection (-1 and itemData all ones without one), the
/// focus ODS_FOCUS | ODS_SELECTED in the highlight's colours, disabled
/// ODS_DISABLED on the button face, rcItem the measured field's, the DC
/// clipped to it; of a fixed and a variable owner-drawn combo, with
/// strings and without, two field heights; none of a CBS_DROPDOWN.
#[test]
fn an_owner_drawn_combo_box_has_its_parent_draw_its_field() {
    let rounds = [
        ("CBS_DROPDOWNLIST | CBS_OWNERDRAWFIXED | CBS_HASSTRINGS", 3 | 0x10 | 0x200, 18),
        ("CBS_DROPDOWNLIST | CBS_OWNERDRAWFIXED | CBS_HASSTRINGS", 3 | 0x10 | 0x200, 30),
        ("CBS_DROPDOWNLIST | CBS_OWNERDRAWVARIABLE | CBS_HASSTRINGS", 3 | 0x20 | 0x200, 18),
        ("CBS_DROPDOWNLIST | CBS_OWNERDRAWFIXED", 3 | 0x10, 18),
        ("CBS_DROPDOWN | CBS_OWNERDRAWFIXED | CBS_HASSTRINGS", 2 | 0x10 | 0x200, 18),
    ];
    let checked: usize = rounds.into_iter().map(|(heading, style, field)| replay(heading, style, field)).sum();
    assert_eq!(checked, 5 * 9);
}

/// The field's state, colours and rectangle.
#[test]
fn the_fields_state_colours_and_rectangle() {
    assert_eq!(field_state(false, false), (0x1000, 8, 5));
    assert_eq!(field_state(true, false), (0x1011, 14, 13));
    assert_eq!(field_state(false, true), (0x1004, 8, 15));
    assert_eq!(field_rect(150, 24), Rect::new(3, 3, 130, 21));
    assert_eq!(field_rect(150, 36), Rect::new(3, 3, 130, 33));
}
