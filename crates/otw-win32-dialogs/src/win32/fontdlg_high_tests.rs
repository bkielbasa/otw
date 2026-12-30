//! ChooseFontA/W of a 64-bit program whose CHOOSEFONT, LOGFONT, style
//! buffer and hook are above 4 GiB (#2466): all of it is read and
//! written whole, nothing at the low halves, and what comes back is what
//! Windows' printed (`testdata/font2466-windows.txt`, the 64-bit build).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::tests::{arial, flags_of, kept_line, keys, lf_line, out_line, without_truetype};
use super::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};

const CF: u64 = 0x8_0000_1000;
const LF: u64 = 0x8_0000_2000;
const STYLE: u64 = 0x8_0000_3000;
const BUFFER: u64 = 0x8_0000_4000;
const HOOK: u64 = 0x1_4000_1230;

type Hook = Box<dyn FnMut(&mut Memory, [u64; 4]) -> u64>;

/// A 64-bit process's memory anywhere, made as it is written; a call of
/// the hook's thunk goes to `hook`.
struct Memory {
    bytes: std::collections::BTreeMap<u64, u8>,
    thunk: u32,
    hook: Option<Hook>,
    next_region: u32,
}

impl Memory {
    fn new() -> Self {
        Memory { bytes: Default::default(), thunk: 0, hook: None, next_region: 0x3000_0000 }
    }
}

impl GuestMemory for Memory {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.read_bytes_at(u64::from(va), len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.write_bytes_at(u64::from(va), bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        Some((0..len as u64).map(|i| self.bytes.get(&(va + i)).copied().unwrap_or(0)).collect())
    }
    fn write_bytes_at(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        for (i, &b) in bytes.iter().enumerate() {
            self.bytes.insert(va + i as u64, b);
        }
        Some(())
    }
    fn map_region(&mut self, _preferred: u32, size: u32) -> Option<u32> {
        let at = self.next_region;
        self.next_region += (size + 0xFFFF) & !0xFFFF;
        Some(at)
    }
    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        if func != self.thunk || args.len() < 4 {
            return None;
        }
        let mut hook = self.hook.take()?;
        let answer = hook(self, [args[0], args[1], args[2], args[3]]);
        self.hook = Some(hook);
        Some(answer)
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        self.call_guest_wide(u32::try_from(func).ok()?, args)
    }
}

fn context() -> ApiContext {
    let ctx = super::tests::context();
    ctx.shared.borrow_mut().x64 = true;
    ctx
}

fn call(ctx: &ApiContext, m: &mut Memory, name: &str) -> u64 {
    let outcome = SystemCalls::call(ctx, m, "COMDLG32.dll", &ImportName::ByName(name.into()), &Args::new(vec![CF], true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn low_half_untouched(m: &Memory) {
    let written: Vec<u64> = m.bytes.range(..0x1_0000).map(|(&a, _)| a).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// The probe's CHOOSEFONT at CF: 104 bytes, its LOGFONT, style buffer
/// and hook above 4 GiB.
fn choose_font(ctx: &ApiContext, m: &mut Memory, flags: u32, font: &Font, wide: bool, style: &str) -> View {
    let view = View::new_at(&*m, &CHOOSEFONT, CF);
    view.set(m, 0, 104);
    view.set_wide(m, 3, LF);
    view.set(m, 4, -7i32 as u32);
    view.set(m, 5, flags);
    view.set(m, 6, 0x12_3456);
    view.set_wide(m, 8, HOOK);
    view.set_wide(m, 11, STYLE);
    view.set(m, 12, 0x7777);
    put_font(m, LF, font, wide);
    if wide {
        unicode::write_wide_at(m, STYLE, &style.encode_utf16().collect::<Vec<u16>>(), true);
    } else {
        m.write_bytes_at(STYLE, &[style.as_bytes(), &[0]].concat());
    }
    m.thunk = crate::win32::x64::code(ctx, m, HOOK);
    view
}

fn out(m: &mut Memory, view: &View, wide: bool) -> String {
    let style = if wide { String::from_utf16_lossy(&unicode::read_wstr_at(m, STYLE)) } else { unicode::ansi_to_string(&crate::win32::read_cstr_at(m, STYLE)) };
    out_line(view.get32(m, 4) as i32, view.get32(m, 12) as u16, view.get32(m, 6), view.get32(m, 5), &style)
}

/// ChooseFontW: the hook gets WM_INITDIALOG with the CHOOSEFONT whole
/// and asks the dialog for its font into a buffer above 4 GiB; Enter
/// writes the LOGFONT, iPointSize and nFontType where they are.
#[test]
fn a_font_is_written_into_a_choosefont_above_4_gib() {
    let ctx = context();
    let mut m = Memory::new();
    let view = choose_font(&ctx, &mut m, flags_of("init"), &arial(-16, 700, 1), true, "");
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    {
        let (seen, ctx) = (seen.clone(), ctx.clone());
        m.hook = Some(Box::new(move |m: &mut Memory, [hwnd, msg, _wparam, lparam]| {
            if msg as u32 == user::WM_INITDIALOG {
                let whole = [u64::from(WM_CHOOSEFONT_GETLOGFONT), 0, BUFFER];
                let answer = crate::win32::x64::as_call(&ctx, &whole, || user::send(&ctx, m, hwnd as u32, WM_CHOOSEFONT_GETLOGFONT, 0, BUFFER as u32));
                seen.borrow_mut().push(format!("init {lparam:#x} answer={answer}"));
                seen.borrow_mut().push(format!("init: {}", lf_line(&read_font(m, BUFFER, true).unwrap())));
            }
            0
        }));
    }
    keys(&ctx, "\n");
    assert_eq!(call(&ctx, &mut m, "ChooseFontW"), 1);
    assert_eq!(*seen.borrow(), ["init 0x800001000 answer=0", kept_line("init", "init: ")]);
    assert_eq!(format!("lf: {}", lf_line(&read_font(&mut m, LF, true).unwrap())), kept_line("init", "lf: "));
    assert_eq!(out(&mut m, &view, true), without_truetype(kept_line("init", "out: ")));
    assert_eq!(view.get(&mut m, 3), LF, "lpLogFont as it was");
    low_half_untouched(&m);
}

/// ChooseFontA with CF_EFFECTS and CF_USESTYLE: the hook unchecks
/// Strikeout and picks Olive; the LOGFONTA, rgbColors, Flags
/// (CF_NOSTYLESEL: lpszStyle named no style) and the style's buffer are
/// written where they are. Cancelled, nothing is.
#[test]
fn an_ansi_choosefont_above_4_gib_gets_its_effects_and_style() {
    let ctx = context();
    let mut m = Memory::new();
    let given = Font { underline: 1, strike: 1, ..arial(-16, 400, 0) };
    let view = choose_font(&ctx, &mut m, flags_of("ansi"), &given, false, "Nosuchstyle");
    view.set(&mut m, 6, 0xFF);
    {
        let ctx = ctx.clone();
        m.hook = Some(Box::new(move |m: &mut Memory, [hwnd, msg, _wparam, _lparam]| {
            if msg as u32 == user::WM_INITDIALOG {
                let dialog = hwnd as u32;
                user::send(&ctx, m, controls::dialog_item_of(&ctx, dialog, CHX1), 0x00F1, 0, 0);
                let colours = controls::dialog_item_of(&ctx, dialog, CMB4);
                user::send(&ctx, m, colours, 0x014E, 3, 0);
                user::send(&ctx, m, dialog, 0x0111, (1 << 16) | CMB4, colours);
            }
            0
        }));
    }
    keys(&ctx, "\n");
    assert_eq!(call(&ctx, &mut m, "ChooseFontA"), 1);
    assert_eq!(format!("lf: {}", lf_line(&read_font(&mut m, LF, false).unwrap())), kept_line("ansi", "lf: "));
    assert_eq!(out(&mut m, &view, false), without_truetype(kept_line("ansi", "out: ")));
    low_half_untouched(&m);

    // Escape: FALSE, no error, all as it was.
    let mut m = Memory::new();
    let view = choose_font(&ctx, &mut m, flags_of("cancel"), &arial(-16, 700, 1), false, "");
    m.hook = Some(Box::new(|_m: &mut Memory, _| 0));
    keys(&ctx, "\x1b");
    assert_eq!(call(&ctx, &mut m, "ChooseFontA"), 0);
    assert_eq!(filedlg::extended_error(&ctx), 0);
    assert_eq!(format!("lf: {}", lf_line(&read_font(&mut m, LF, false).unwrap())), kept_line("cancel", "lf: "));
    assert_eq!(out(&mut m, &view, false), without_truetype(kept_line("cancel", "out: ")));
    low_half_untouched(&m);

    // lStructSize of the 32-bit structure: CDERR_STRUCTSIZE.
    view.set(&mut m, 0, 60);
    assert_eq!(call(&ctx, &mut m, "ChooseFontW"), 0);
    assert_eq!(filedlg::extended_error(&ctx), 1);
}
