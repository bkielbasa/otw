//! A 64-bit program's property sheet whose PROPSHEETHEADER, pages,
//! templates and strings are above 4 GiB (#2161): PropertySheetW reads
//! the header in its x64 layout at its whole address (pszCaption,
//! ppsp/phpage, pfnCallback whole), each PROPSHEETPAGE there (pResource
//! with PSP_DLGINDIRECT, pszTitle, pfnDlgProc), and the page's dialog is
//! made from its template with its control, its procedure (above 4 GiB,
//! through a thunk) getting the sheet's copy of the page, lParam whole.
//! CreatePropertySheetPageW copies a page above 4 GiB. Nothing is
//! written in the low 64 KiB, where the cut addresses would be.
//!
//! x64 layouts: PROPSHEETHEADER (dwSize 0, dwFlags 4, hwndParent 8,
//! hInstance 16, pszCaption 32, nPages 40, nStartPage 48, ppsp 56,
//! pfnCallback 64); PROPSHEETPAGE (dwSize 0, dwFlags 4, hInstance 8,
//! pResource 16, pszTitle 32, pfnDlgProc 40, lParam 48).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::Controls;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const HEADER: u64 = 0x8_0000_0800;
const PAGE_TEMPLATE: u64 = 0x8_0000_2000;
const PAGES: u64 = 0x8_0000_4000;
const CAPTION: u64 = 0x8_0000_6000;
const TITLE: u64 = 0x8_0000_6100;
const HANDLES: u64 = 0x8_0000_7000;
/// The page's procedure and the sheet's callback: code above 4 GiB.
const PAGE_PROC: u64 = 0x1_4000_3000;
const CALLBACK: u64 = 0x1_4000_4000;
const PAGE_PARAM: u64 = 0x9_8765_4321;

const WM_INITDIALOG: u64 = 0x0110;
const PSH_PROPSHEETPAGE: u32 = 0x8;
const PSH_USECALLBACK: u32 = 0x100;
const PSH_MODELESS: u32 = 0x400;
const PSP_DLGINDIRECT: u32 = 0x1;
const PSP_USETITLE: u32 = 0x8;

/// A 64-bit process's memory anywhere, made as it is written, that runs
/// the program's code: the calls (to the address the program has, a
/// thunk followed) and what the page's PROPSHEETPAGE said when its
/// WM_INITDIALOG came (pResource, lParam).
struct Memory {
    bytes: std::collections::BTreeMap<u64, u8>,
    next_region: u32,
    calls: Vec<(u64, Vec<u64>)>,
    page_seen: Vec<(u64, u64)>,
}

impl Memory {
    fn new() -> Self {
        Memory { bytes: Default::default(), next_region: 0x3000_0000, calls: Vec::new(), page_seen: Vec::new() }
    }

    fn target(&mut self, func: u64) -> u64 {
        match self.read_bytes_at(func, 14) {
            Some(code) if code[..6] == [0xFF, 0x25, 0, 0, 0, 0] => u64::from_le_bytes(code[6..14].try_into().unwrap()),
            _ => func,
        }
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
        if target == PAGE_PROC && args.get(1) == Some(&WM_INITDIALOG) {
            let psp = args[3];
            let seen = (self.read_u64_at(psp + 16).unwrap_or(0), self.read_u64_at(psp + 48).unwrap_or(0));
            self.page_seen.push(seen);
            return Some(1);
        }
        Some(0)
    }
    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        self.call_guest_at(u64::from(func), args)
    }
    fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
        let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
        self.call_guest_at(u64::from(func), &wide).map(|value| value as u32)
    }
}

fn context() -> ApiContext {
    let procs: Vec<(u32, &str)> = crate::win32::BUILTIN_PROCS.iter().enumerate().map(|(i, &name)| (0x7000_0000 + i as u32 * 4, name)).collect();
    let ctx = ApiContext {
        procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        ..ApiContext::default()
    };
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    ctx.shared.borrow_mut().x64 = true;
    ctx
}

fn call(ctx: &ApiContext, m: &mut Memory, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, "COMCTL32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

/// A page's DLGTEMPLATEEX: WS_CHILD | DS_CONTROL | DS_SETFONT, 200 x 120,
/// MS Shell Dlg 8, a button "Zastosuj ✓" (id 300) at (7, 7).
fn page_template() -> Vec<u8> {
    let mut t = Vec::new();
    let words = |t: &mut Vec<u8>, values: &[u16]| values.iter().for_each(|v| t.extend_from_slice(&v.to_le_bytes()));
    let longs = |t: &mut Vec<u8>, values: &[u32]| values.iter().for_each(|v| t.extend_from_slice(&v.to_le_bytes()));
    words(&mut t, &[1, 0xFFFF]);
    longs(&mut t, &[0, 0, 0x4000_0440]);
    words(&mut t, &[1, 0, 0, 200, 120, 0, 0]);
    t.extend(wide(""));
    words(&mut t, &[8, 400]);
    t.extend([0, 1]);
    t.extend(wide("MS Shell Dlg"));
    while t.len() % 4 != 0 {
        t.push(0);
    }
    longs(&mut t, &[0, 0, 0x5001_0000]);
    words(&mut t, &[7, 7, 50, 14]);
    longs(&mut t, &[300]);
    words(&mut t, &[0xFFFF, 0x0080]);
    t.extend(wide("Zastosuj ✓"));
    words(&mut t, &[0]);
    t
}

/// The page's PROPSHEETPAGEW (72 bytes) at `at`.
fn page(m: &mut Memory, at: u64) {
    m.write_bytes_at(at, &[0; 72]).unwrap();
    m.write_u32_at(at, 72).unwrap();
    m.write_u32_at(at + 4, PSP_DLGINDIRECT | PSP_USETITLE).unwrap();
    for (offset, value) in [(16, PAGE_TEMPLATE), (32, TITLE), (40, PAGE_PROC), (48, PAGE_PARAM)] {
        m.write_u64_at(at + offset, value).unwrap();
    }
}

/// The PROPSHEETHEADERW (72 bytes) at HEADER: one page at `pages`.
fn header(m: &mut Memory, flags: u32, pages: u64) {
    m.write_bytes_at(HEADER, &[0; 72]).unwrap();
    m.write_u32_at(HEADER, 72).unwrap();
    m.write_u32_at(HEADER + 4, flags).unwrap();
    m.write_u64_at(HEADER + 32, CAPTION).unwrap();
    m.write_u32_at(HEADER + 40, 1).unwrap();
    m.write_u64_at(HEADER + 56, pages).unwrap();
    m.write_u64_at(HEADER + 64, CALLBACK).unwrap();
}

/// The sheet's caption, its page's tab title and the page's controls.
fn sheet(ctx: &ApiContext, hwnd: u32) -> (String, Vec<String>, Vec<(String, u32)>) {
    let shared = ctx.shared.borrow();
    let caption = shared.gui.window(hwnd).expect("the sheet").title.clone();
    let state = shared.gui.ext.get::<Controls>().property_sheets.get(&hwnd).expect("the sheet's state");
    let titles = state.pages.iter().map(|p| String::from_utf16_lossy(&p.title)).collect();
    let page = state.pages[0].hwnd;
    assert_ne!(page, 0, "the page made");
    let controls = shared.gui.windows.iter().filter(|w| w.parent == page).map(|w| (w.title.clone(), w.id)).collect();
    (caption, titles, controls)
}

#[test]
fn a_property_sheet_and_its_pages_above_4_gib_are_read_whole() {
    for by_handle in [false, true] {
        let what = if by_handle { "phpage" } else { "ppsp" };
        let ctx = context();
        let mut m = Memory::new();
        m.write_bytes_at(PAGE_TEMPLATE, &page_template()).unwrap();
        m.write_bytes_at(CAPTION, &wide("Właściwości")).unwrap();
        m.write_bytes_at(TITLE, &wide("Ogólne")).unwrap();
        page(&mut m, PAGES);
        if by_handle {
            let handle = call(&ctx, &mut m, "CreatePropertySheetPageW", &[PAGES]);
            assert!(handle != 0 && handle < 0x1_0000_0000, "{what}: a copy of OTW's");
            assert_eq!(m.read_bytes_at(handle, 72).unwrap(), m.read_bytes_at(PAGES, 72).unwrap(), "{what}: the page copied whole");
            m.write_u64_at(HANDLES, handle).unwrap();
            header(&mut m, PSH_MODELESS | PSH_USECALLBACK, HANDLES);
        } else {
            header(&mut m, PSH_PROPSHEETPAGE | PSH_MODELESS | PSH_USECALLBACK, PAGES);
        }
        let hwnd = call(&ctx, &mut m, "PropertySheetW", &[HEADER]) as u32;
        assert!(hwnd != 0 && hwnd != u32::MAX, "{what}: the sheet made");
        let (caption, titles, controls) = sheet(&ctx, hwnd);
        assert_eq!(caption, "Właściwości", "{what}: pszCaption");
        assert_eq!(titles, ["Ogólne"], "{what}: pszTitle");
        assert_eq!(controls, [("Zastosuj ✓".to_string(), 300)], "{what}: the page from pResource");
        // The page's procedure through a thunk, the sheet's copy of its
        // PROPSHEETPAGE (pResource and lParam whole in it).
        assert_eq!(m.page_seen, [(PAGE_TEMPLATE, PAGE_PARAM)], "{what}: WM_INITDIALOG");
        // pfnCallback: PSCB_PRECREATE, then PSCB_INITIALIZED.
        let callbacks: Vec<u64> = m.calls.iter().filter(|(f, _)| *f == CALLBACK).map(|(_, a)| a[1]).collect();
        assert_eq!(callbacks, [2, 1], "{what}: pfnCallback");
        m.low_half_untouched();
    }
}
