//! Dialog templates a 64-bit program builds in its own memory above
//! 4 GiB (#2161): CreateDialogIndirectParamA/W and
//! DialogBoxIndirectParamA/W parse the DLGTEMPLATEEX at its whole
//! address (its title, font and items' classes, texts and creation
//! data), call the procedure (above 4 GiB, through a thunk) with
//! dwInitParam whole as WM_INITDIALOG's lParam, and hand a control's
//! creation data whole as its WM_CREATE's lpCreateParams.
//! CreateDialogParamA/W and DialogBoxParamA/W take a template name above
//! 4 GiB whose low half is under 0x10000 as a name, not an ID;
//! LoadMenuIndirectA/W, LoadMenuA/W and LoadAcceleratorsA/W the same.
//! The dialogs come out as the same template at a low address makes
//! them, and nothing is written in the low 64 KiB, where the cut
//! addresses would be.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

/// The program's template (its low half 0x1000) and strings.
const TEMPLATE: u64 = 0x8_0000_1000;
const NAME: u64 = 0x8_0000_3000;
const MENU: u64 = 0x8_0000_5000;
/// The same template at a low address, for the comparison.
const LOW_TEMPLATE: u64 = 0x2_0000;
/// The dialog procedure: code above 4 GiB (a 64-bit EXE's).
const DIALOG_PROC: u64 = 0x1_4000_2000;
const LOW_DIALOG_PROC: u64 = 0x0040_3000;
/// The window procedure of the program's control class "Mine".
const CLASS_PROC: u64 = 0x0040_1000;
const INIT: u64 = 0x9_1234_5678;
/// A module with a resource (`user::resource_module`).
const BASE: u32 = 0x40_0000;

const WM_CREATE: u64 = 0x0001;
const WM_NCCREATE: u64 = 0x0081;
const WM_INITDIALOG: u64 = 0x0110;

/// A 64-bit process's memory anywhere, made as it is written, that runs
/// the program's procedures: the calls (to the address the program has,
/// a thunk followed), each WM_CREATE's lpCreateParams.
struct Memory {
    bytes: std::collections::BTreeMap<u64, u8>,
    next_region: u32,
    calls: Vec<(u64, Vec<u64>)>,
    create_params: Vec<u64>,
    /// The process, and what each dialog was when its WM_INITDIALOG
    /// came (a modal one is gone once DialogBox returns).
    ctx: Option<ApiContext>,
    initialised: Vec<Made>,
}

impl Memory {
    fn new() -> Self {
        Memory { bytes: Default::default(), next_region: 0x3000_0000, calls: Vec::new(), create_params: Vec::new(), ctx: None, initialised: Vec::new() }
    }

    /// The code a call of `func` runs: through a thunk's `jmp [rip]`.
    fn target(&mut self, func: u64) -> u64 {
        match self.read_bytes_at(func, 14) {
            Some(code) if code[..6] == [0xFF, 0x25, 0, 0, 0, 0] => u64::from_le_bytes(code[6..14].try_into().unwrap()),
            _ => func,
        }
    }

    /// The messages `proc` got: (message, wParam, lParam).
    fn messages(&self, proc: u64) -> Vec<(u64, u64, u64)> {
        self.calls.iter().filter(|(f, a)| *f == proc && a.len() >= 4).map(|(_, a)| (a[1], a[2], a[3])).collect()
    }

    fn low_half_untouched(&self) {
        let written: Vec<u64> = self.bytes.range(..0x1_0000).map(|(&a, _)| a).take(4).collect();
        assert!(written.is_empty(), "written at the low halves: {written:x?}");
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
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        let target = self.target(func);
        self.calls.push((target, args.to_vec()));
        let msg = args.get(1).copied().unwrap_or(0);
        Some(match target {
            CLASS_PROC if msg == WM_NCCREATE => 1,
            CLASS_PROC if msg == WM_CREATE => {
                let params = self.read_u64_at(args[3]).unwrap_or(0);
                self.create_params.push(params);
                0
            }
            DIALOG_PROC | LOW_DIALOG_PROC if msg == WM_INITDIALOG => {
                if let Some(ctx) = self.ctx.clone() {
                    self.initialised.push(made(&ctx, args[0] as u32));
                }
                1
            }
            _ => 0,
        })
    }
    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        self.call_guest_at(u64::from(func), args)
    }
    fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
        let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
        self.call_guest_at(u64::from(func), &wide).map(|value| value as u32)
    }
}

/// The built-in window procedures and classes, a screen, a 64-bit
/// process, and the program's class "Mine" (its procedure CLASS_PROC).
fn context(m: &mut Memory) -> ApiContext {
    let procs: Vec<(u32, &str)> = crate::win32::BUILTIN_PROCS.iter().enumerate().map(|(i, &name)| (0x7000_0000 + i as u32 * 4, name)).collect();
    let ctx = ApiContext {
        procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        ..ApiContext::default()
    };
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    ctx.shared.borrow_mut().x64 = true;
    use crate::win32::x64::{View, WNDCLASSEX};
    let (class, name) = (0x1_8000u32, 0x1_8100u64);
    m.write_bytes_at(name, &wide("Mine")).unwrap();
    let view = View::new(&*m, &WNDCLASSEX, class);
    view.set(m, 0, WNDCLASSEX.size(true));
    // (CS_GLOBALCLASS: a DLL's dialog has a control of it too, #2716.)
    view.set(m, 1, 0x4000);
    view.set_wide(m, 2, CLASS_PROC);
    view.set_wide(m, 10, name);
    assert_ne!(call(&ctx, m, "RegisterClassExW", &[u64::from(class)]), 0);
    m.ctx = Some(ctx.clone());
    ctx
}

fn call(ctx: &ApiContext, m: &mut Memory, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, "USER32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

fn align(t: &mut Vec<u8>) {
    while t.len() % 4 != 0 {
        t.push(0);
    }
}

/// The offset of the third item's creation data in [`template`].
fn creation_data_offset() -> u64 {
    let t = template();
    let at = t.windows(4).rposition(|w| w == [1, 2, 3, 4]).unwrap();
    at as u64
}

/// A DLGTEMPLATEEX: WS_POPUP | WS_CAPTION | DS_SETFONT, 200 x 100 at
/// (10, 10), "Ustawienia ✓" in Segoe UI 9 (weight 400), with an OK
/// button (id 1, class by ordinal), a static by class name (id 100,
/// "Nazwa: Żółw") and a "Mine" (id 200) whose creation data is
/// 1, 2, 3, 4.
fn template() -> Vec<u8> {
    let mut t = Vec::new();
    let words = |t: &mut Vec<u8>, values: &[u16]| values.iter().for_each(|v| t.extend_from_slice(&v.to_le_bytes()));
    let longs = |t: &mut Vec<u8>, values: &[u32]| values.iter().for_each(|v| t.extend_from_slice(&v.to_le_bytes()));
    words(&mut t, &[1, 0xFFFF]);
    longs(&mut t, &[0, 0, 0x80C0_0040]);
    words(&mut t, &[3, 10, 10, 200, 100, 0, 0]);
    t.extend(wide("Ustawienia ✓"));
    words(&mut t, &[9, 400]);
    t.extend([0, 1]);
    t.extend(wide("Segoe UI"));
    let item = |t: &mut Vec<u8>, style: u32, rect: [u16; 4], id: u32, class: &[u8], title: &str, data: &[u8]| {
        align(t);
        longs(t, &[0, 0, style]);
        words(t, &rect);
        longs(t, &[id]);
        t.extend_from_slice(class);
        t.extend(wide(title));
        words(t, &[data.len() as u16]);
        t.extend_from_slice(data);
    };
    item(&mut t, 0x5001_0001, [140, 80, 50, 14], 1, &[0xFF, 0xFF, 0x80, 0], "OK", &[]);
    item(&mut t, 0x5000_0000, [7, 7, 60, 8], 100, &wide("Static"), "Nazwa: Żółw", &[]);
    item(&mut t, 0x5000_0000, [7, 20, 100, 40], 200, &wide("Mine"), "", &[1, 2, 3, 4]);
    t
}

/// A dialog's title, size and font, and its controls' classes, texts,
/// ids and places.
type Made = (String, (i32, i32), Option<(Vec<u8>, i32)>, Vec<(String, String, u32, i32, i32, i32, i32)>);

/// What a dialog came out as.
fn made(ctx: &ApiContext, dialog: u32) -> Made {
    let shared = ctx.shared.borrow();
    let window = shared.gui.window(dialog).expect("the dialog");
    let font = match shared.gdi.objects.get(&window.font) {
        Some(crate::win32::gdi::GdiObject::Font(font)) => Some((font.face.clone(), font.height)),
        _ => None,
    };
    // (By id: the window list is in z-order.)
    let mut children: Vec<_> = shared.gui.windows.iter().filter(|w| w.parent == dialog).map(|w| (w.class.clone(), w.title.clone(), w.id, w.x, w.y, w.width, w.height)).collect();
    children.sort_by_key(|c| c.2);
    (window.title.clone(), (window.width, window.height), font, children)
}

fn check_made(what: &str, made: &Made) {
    assert_eq!(made.0, "Ustawienia ✓", "{what}: the title");
    assert_eq!(made.2, Some((b"Segoe UI".to_vec(), -12)), "{what}: the font");
    let controls: Vec<(&str, &str, u32)> = made.3.iter().map(|c| (c.0.as_str(), c.1.as_str(), c.2)).collect();
    assert_eq!(controls, [("Button", "OK", 1), ("Static", "Nazwa: Żółw", 100), ("Mine", "", 200)], "{what}: the controls");
}

#[test]
fn an_indirect_template_above_4_gib_makes_its_dialog_with_its_controls_font_and_procedure() {
    for name in ["CreateDialogIndirectParamW", "CreateDialogIndirectParamA", "DialogBoxIndirectParamW", "DialogBoxIndirectParamA"] {
        let mut m = Memory::new();
        let ctx = context(&mut m);
        m.write_bytes_at(TEMPLATE, &template()).unwrap();
        m.write_bytes_at(LOW_TEMPLATE, &template()).unwrap();
        let result = call(&ctx, &mut m, name, &[0, TEMPLATE, 0, DIALOG_PROC, INIT]);
        if name.starts_with("Create") {
            let dialog = ctx.shared.borrow().gui.windows.iter().find(|w| w.class == "#32770").map(|w| w.hwnd);
            assert_eq!(Some(result), dialog.map(u64::from), "{name}");
        } else {
            assert_eq!(result, 2, "{name}: headless, cancelled");
        }
        // (As it was when its procedure got WM_INITDIALOG.)
        let high = m.initialised.first().cloned().unwrap_or_else(|| panic!("{name}: no dialog"));
        check_made(name, &high);
        // The procedure called through a thunk, dwInitParam whole.
        let init: Vec<u64> = m.messages(DIALOG_PROC).iter().filter(|c| c.0 == WM_INITDIALOG).map(|c| c.2).collect();
        assert_eq!(init, [INIT], "{name}: WM_INITDIALOG's lParam");
        // The control's creation data where the template has it.
        assert_eq!(m.create_params, [TEMPLATE + creation_data_offset()], "{name}: lpCreateParams");
        assert_eq!(m.read_bytes_at(m.create_params[0], 4).unwrap(), [1, 2, 3, 4], "{name}");
        m.low_half_untouched();
        // The same as the template at a low address makes it.
        if name.starts_with("Create") {
            let low = call(&ctx, &mut m, name, &[0, LOW_TEMPLATE, 0, LOW_DIALOG_PROC, 0x5000]) as u32;
            assert_ne!(low, 0, "{name}");
            assert_eq!(m.initialised.get(1), Some(&high), "{name}: as from a low address");
            assert_eq!(m.create_params[1], LOW_TEMPLATE + creation_data_offset(), "{name}");
        }
    }
}

/// #2379: a dwInitParam that fits 32 bits is WM_INITDIALOG's lParam as
/// it is, whichever of the call's arguments above 4 GiB has its low
/// half (the template's, the procedure's).
#[test]
fn an_init_param_that_fits_is_not_an_argument_above_4_gib_with_its_low_half() {
    for name in ["CreateDialogIndirectParamW", "CreateDialogIndirectParamA", "DialogBoxIndirectParamW", "DialogBoxIndirectParamA"] {
        for param in [TEMPLATE & 0xFFFF_FFFF, DIALOG_PROC & 0xFFFF_FFFF, 0] {
            let mut m = Memory::new();
            let ctx = context(&mut m);
            m.write_bytes_at(TEMPLATE, &template()).unwrap();
            call(&ctx, &mut m, name, &[0, TEMPLATE, 0, DIALOG_PROC, param]);
            let init: Vec<u64> = m.messages(DIALOG_PROC).iter().filter(|c| c.0 == WM_INITDIALOG).map(|c| c.2).collect();
            assert_eq!(init, [param], "{name}: WM_INITDIALOG's lParam");
        }
    }
}

#[test]
fn a_template_name_above_4_gib_is_a_name_not_an_id() {
    for name in ["CreateDialogParamW", "CreateDialogParamA", "DialogBoxParamW", "DialogBoxParamA"] {
        let mut m = Memory::new();
        let ctx = context(&mut m);
        crate::win32::user::resource_module(&mut m, BASE, 5, 100, &template());
        // "#100", its low half 0x3000 (an ID if cut).
        let text = if name.ends_with('W') { wide("#100") } else { b"#100\0".to_vec() };
        m.write_bytes_at(NAME, &text).unwrap();
        let result = call(&ctx, &mut m, name, &[u64::from(BASE), NAME, 0, DIALOG_PROC, INIT]);
        if name.starts_with("Create") {
            let dialog = ctx.shared.borrow().gui.windows.iter().find(|w| w.class == "#32770").map(|w| w.hwnd);
            assert_eq!(Some(result), dialog.map(u64::from), "{name}");
        } else {
            assert_eq!(result, 2, "{name}: headless, cancelled");
        }
        check_made(name, m.initialised.first().unwrap_or_else(|| panic!("{name}: no dialog")));
        let init: Vec<u64> = m.messages(DIALOG_PROC).iter().filter(|c| c.0 == WM_INITDIALOG).map(|c| c.2).collect();
        assert_eq!(init, [INIT], "{name}: WM_INITDIALOG's lParam");
        m.low_half_untouched();
    }
}

/// A MENUEX template: "&Plik" { "Żółw" (301) }, "&Edycja" (302).
fn menuex() -> Vec<u8> {
    let mut t = Vec::new();
    t.extend(1u16.to_le_bytes());
    t.extend(4u16.to_le_bytes());
    t.extend(0u32.to_le_bytes());
    let item = |t: &mut Vec<u8>, id: u32, flags: u16, text: &str| {
        t.extend([0u8; 8]);
        t.extend(id.to_le_bytes());
        t.extend(flags.to_le_bytes());
        t.extend(wide(text));
        align(t);
    };
    item(&mut t, 0, 0x01, "&Plik");
    t.extend(0u32.to_le_bytes());
    item(&mut t, 301, 0x80, "Żółw");
    item(&mut t, 302, 0x80, "&Edycja");
    t
}

fn menu_texts(ctx: &ApiContext, menu: u32) -> Vec<(u32, String, usize)> {
    let shared = ctx.shared.borrow();
    let items = &shared.gui.menus.get(&menu).expect("a menu").items;
    items.iter().map(|i| (i.id, String::from_utf16_lossy(&i.text), shared.gui.menus.get(&i.submenu).map_or(0, |s| s.items.len()))).collect()
}

#[test]
fn menu_templates_names_and_accelerator_names_above_4_gib_are_whole() {
    let expected = vec![(0, "&Plik".to_string(), 1), (302, "&Edycja".to_string(), 0)];
    for name in ["LoadMenuIndirectW", "LoadMenuIndirectA"] {
        let mut m = Memory::new();
        let ctx = context(&mut m);
        m.write_bytes_at(MENU, &menuex()).unwrap();
        m.write_bytes_at(LOW_TEMPLATE, &menuex()).unwrap();
        let menu = call(&ctx, &mut m, name, &[MENU]) as u32;
        assert_eq!(menu_texts(&ctx, menu), expected, "{name}");
        let low = call(&ctx, &mut m, name, &[LOW_TEMPLATE]) as u32;
        assert_eq!(menu_texts(&ctx, low), expected, "{name}: as from a low address");
        m.low_half_untouched();
    }
    for name in ["LoadMenuW", "LoadMenuA"] {
        let mut m = Memory::new();
        let ctx = context(&mut m);
        crate::win32::user::resource_module(&mut m, BASE, 4, 100, &menuex());
        let text = if name == "LoadMenuW" { wide("#100") } else { b"#100\0".to_vec() };
        m.write_bytes_at(NAME, &text).unwrap();
        let menu = call(&ctx, &mut m, name, &[u64::from(BASE), NAME]) as u32;
        assert_ne!(menu, 0, "{name}");
        assert_eq!(menu_texts(&ctx, menu), expected, "{name}");
        m.low_half_untouched();
    }
    // ACCELTABLEENTRY: FVIRTKEY | FCONTROL, 'S', 100; the last one
    // (0x80) FVIRTKEY, F5, 101.
    let table = [[0x09u8, 0, 0x53, 0, 100, 0, 0, 0], [0x81, 0, 0x74, 0, 101, 0, 0, 0]].concat();
    for name in ["LoadAcceleratorsW", "LoadAcceleratorsA"] {
        let mut m = Memory::new();
        let ctx = context(&mut m);
        crate::win32::user::resource_module(&mut m, BASE, 9, 7, &table);
        let text = if name.ends_with('W') { wide("#7") } else { b"#7\0".to_vec() };
        m.write_bytes_at(NAME, &text).unwrap();
        let handle = call(&ctx, &mut m, name, &[u64::from(BASE), NAME]) as u32;
        assert_eq!(ctx.shared.borrow().gui.accelerators.get(&handle), Some(&vec![(0x09, 0x53, 100), (0x01, 0x74, 101)]), "{name}");
        m.low_half_untouched();
    }
}

/// The u32 forms a 32-bit program's calls and OTW's own use read the
/// same template below 4 GiB as the whole one does.
#[test]
fn parse_template_below_4_gib_is_parse_template_at() {
    let mut m = Memory::new();
    m.write_bytes_at(LOW_TEMPLATE, &template()).unwrap();
    let narrow = super::parse_template(&mut m, LOW_TEMPLATE as u32).unwrap();
    m.write_bytes_at(TEMPLATE, &template()).unwrap();
    let whole = super::parse_template_at(&mut m, TEMPLATE).unwrap();
    assert_eq!(format!("{:?}", narrow.items.iter().map(|i| (&i.class, &i.title, i.id)).collect::<Vec<_>>()), format!("{:?}", whole.items.iter().map(|i| (&i.class, &i.title, i.id)).collect::<Vec<_>>()));
    assert_eq!((narrow.title, narrow.font), (whole.title, whole.font));
    assert_eq!(narrow.items[2].extra_va, LOW_TEMPLATE + creation_data_offset());
    assert_eq!(whole.items[2].extra_va, TEMPLATE + creation_data_offset());
}
