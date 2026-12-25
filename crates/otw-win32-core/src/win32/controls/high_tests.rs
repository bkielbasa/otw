//! The dialog calls take a 64-bit program's pointers whole (#2028): an
//! in-memory template, a template's name, an item's text, a buffer, a
//! BOOL out and a RECT above 4 GiB (the 64-bit MSYS2 runtime's heap at
//! 0x8_0000_0000, whose low half is 0) are read and written there; a name
//! whose low half is under 0x10000 is no resource ID; nothing is written
//! at the low halves.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;
const MODULE: u64 = 0x40_0000;
const DLG_PROC: u64 = 0x40_1000;
const EDIT_ID: u64 = 100;

/// A 64-bit process with the dialog's and the Edit's classes.
fn x64() -> (ApiContext, High) {
    let procs = [(0x7F00_0200, "OTW_EditProc"), (0x7F00_0300, "DefWindowProcA"), (0x7F00_0400, "DefDlgProcA")];
    let ctx = ApiContext {
        procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        ..ApiContext::default()
    };
    crate::win32::user::ensure_builtin_classes(&ctx);
    ctx.shared.borrow_mut().x64 = true;
    (ctx, High::new())
}

fn user32(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, "USER32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn ansi(m: &mut High, at: u64, text: &str) -> u64 {
    let mut bytes = text.as_bytes().to_vec();
    bytes.push(0);
    m.write_bytes_at(at, &bytes).unwrap();
    at
}

fn read_a(m: &mut High, at: u64) -> String {
    String::from_utf8_lossy(&crate::win32::read_cstr_at(m, at)).into_owned()
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// A DLGTEMPLATE (a popup titled "D") with one Edit item `EDIT_ID`.
fn template() -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&0x8000_0000u32.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    for value in [1u16, 0, 0, 100, 50] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    // No menu, the default class, the title.
    for unit in [0u16, 0, u16::from(b'D'), 0] {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    while bytes.len() % 4 != 0 {
        bytes.push(0);
    }
    bytes.extend_from_slice(&0x5000_0000u32.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    for value in [4u16, 4, 60, 12, EDIT_ID as u16, 0xFFFF, 0x81, 0, 0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

#[test]
fn a_dialog_from_a_template_above_4_gib_and_its_item_texts() {
    let (ctx, mut m) = x64();
    let at = HEAP + 0x1000;
    m.write_bytes_at(at, &template()).unwrap();
    let dialog = user32(&ctx, &mut m, "CreateDialogIndirectParamA", &[MODULE, at, 0, DLG_PROC, 0]);
    assert_ne!(dialog, 0, "the template read at its whole address");
    let item = user32(&ctx, &mut m, "GetDlgItem", &[dialog, EDIT_ID]);
    assert_ne!(item, 0, "its Edit item");
    // The text above 4 GiB reaches the Edit whole.
    let text = ansi(&mut m, HEAP + 0x1_0000_0000, "42");
    assert_eq!(user32(&ctx, &mut m, "SetDlgItemTextA", &[dialog, EDIT_ID, text]), 1);
    let buffer = HEAP + 0x2_0000_0000;
    m.write_bytes_at(buffer, &[b'x'; 16]).unwrap();
    assert_eq!(user32(&ctx, &mut m, "GetDlgItemTextA", &[dialog, EDIT_ID, buffer, 16]), 2);
    assert_eq!(read_a(&mut m, buffer), "42");
    // No such item: its buffer emptied there.
    assert_eq!(user32(&ctx, &mut m, "GetDlgItemTextA", &[dialog, 7, buffer, 16]), 0);
    assert_eq!(read_a(&mut m, buffer), "");
    // GetDlgItemInt's lpTranslated above 4 GiB.
    let translated = HEAP + 0x3_0000_0000;
    m.write_u32_at(translated, 7).unwrap();
    assert_eq!(user32(&ctx, &mut m, "GetDlgItemInt", &[dialog, EDIT_ID, translated, 0]), 42);
    assert_eq!(m.read_u32_at(translated), Some(1));
    low_half_untouched(&m);
}

#[test]
fn map_dialog_rect_maps_a_rect_above_4_gib() {
    let (ctx, mut m) = x64();
    let at = HEAP + 0x1000;
    m.write_bytes_at(at, &template()).unwrap();
    let dialog = user32(&ctx, &mut m, "CreateDialogIndirectParamA", &[MODULE, at, 0, DLG_PROC, 0]);
    assert_ne!(dialog, 0);
    let rect = HEAP + 0x1_0000_0000;
    for (index, value) in [0i32, 0, 8, 16].into_iter().enumerate() {
        m.write_u32_at(rect + 4 * index as u64, value as u32).unwrap();
    }
    assert_eq!(user32(&ctx, &mut m, "MapDialogRect", &[dialog, rect]), 1);
    let units = super::dialog_base_units(&ctx.shared.borrow(), dialog as u32);
    let (right, bottom) = super::map_dialog_units(8, 16, units);
    assert_eq!(m.read_u32_at(rect + 8), Some(right as u32));
    assert_eq!(m.read_u32_at(rect + 12), Some(bottom as u32));
    low_half_untouched(&m);
}

#[test]
fn a_dialog_by_a_name_whose_low_half_looks_like_an_id() {
    let (ctx, mut m) = x64();
    crate::win32::nt6::testing::resource_module(&mut m, MODULE, 5, "PANE", &template());
    // The name at 0x8_0000_0030: its low half (0x30) is under 0x10000.
    let name = ansi(&mut m, HEAP + 0x30, "pane");
    let dialog = user32(&ctx, &mut m, "CreateDialogParamA", &[MODULE, name, 0, DLG_PROC, 0]);
    assert_ne!(dialog, 0, "the template found by its name");
    assert_ne!(user32(&ctx, &mut m, "GetDlgItem", &[dialog, EDIT_ID]), 0);
}
