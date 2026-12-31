//! Unit tests migrated from `otw-win32-core` that exercise `UxTheme.dll`
//! API sets, export detours, ordinals, frame changes and system fonts (#2821).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::iat::IatEntry;
use crate::kernel::pe::ImportName;
use crate::kernel::thunk::{testing::detour, Width};
use crate::win32::nt6::testing::{x64, Calls, Sparse};
use crate::win32::user::{def_window_proc, set_window_pos, WM_SIZE, WM_WINDOWPOSCHANGED, WM_WINDOWPOSCHANGING, WS_POPUP};
use crate::win32::{sysaddr, ApiContext, GuestClass, GuestMemory, GuestWindow};

// ── From `api_set_hosts_tests.rs` (#2138) ─────────────────────────────────

#[test]
fn uxthemes_api_set_loads_and_binds_as_uxtheme() {
    let (set, host, function) = ("ext-ms-win-uxtheme-themes-l1-1-0.dll", "UxTheme.dll", "OpenThemeData");
    assert_eq!(crate::win32::api_set_host(set), Some(host));
    for is_x64 in [false, true] {
        let (mut ctx, _) = x64();
        ctx.shared.borrow_mut().x64 = is_x64;
        ctx.builtin = std::rc::Rc::new([("__dynamic_base".to_owned(), 0x7000_0000)].into_iter().collect());
        let mut memory = Sparse::new(if is_x64 { 8 } else { 4 });
        let k32 = |memory: &mut Sparse, fn_name: &str, text: &str, then: &[u32]| {
            memory.write_bytes(0x10400, &[text.as_bytes(), b"\0"].concat()).unwrap();
            let args: Vec<u32> = then.iter().copied().chain([0x10400]).collect();
            crate::win32::dispatch_with_memory(&ctx, memory, "KERNEL32.dll", &ImportName::ByName(fn_name.into()), &args, 0).unwrap().value
        };
        let module = k32(&mut memory, "LoadLibraryA", set, &[]);
        assert_ne!(module, 0);
        assert_eq!(module, k32(&mut memory, "LoadLibraryA", host, &[]));
        let address = k32(&mut memory, "GetProcAddress", function, &[module]);
        assert_ne!(address, 0);
        let shared = ctx.shared.borrow();
        let at = shared.dynamic_imports.iter().position(|(_, name)| name == function).expect("a dynamic thunk");
        assert!(shared.dynamic_imports[at].0.eq_ignore_ascii_case(host));
    }
    let (ctx, _) = x64();
    let name = ImportName::ByName(function.into());
    assert!(crate::win32::arg_count(host, &name).is_some());
    assert_eq!(crate::win32::arg_count(set, &name), crate::win32::arg_count(host, &name));
    assert!(crate::win32::x64::arg_count(&ctx, host, &name).is_some());
    assert_eq!(crate::win32::x64::arg_count(&ctx, set, &name), crate::win32::x64::arg_count(&ctx, host, &name));
}

// ── From `nt/exports_detour_tests.rs` & `sysaddr_tests.rs` (#2530, #2588) ─

#[test]
fn what_nanazip_detours_in_uxtheme_has_room_for_it() {
    let (mut ctx, _) = x64();
    ctx.builtin = std::rc::Rc::new([("__dynamic_base".to_owned(), 0x7000_0000)].into_iter().collect());
    let mut memory = Sparse::new(8);
    for (base, _, headers) in crate::kernel::memory::system_images64() {
        memory.write_bytes(base, &headers).unwrap();
    }
    crate::win32::nt::ntdll_exports(&ctx, &mut memory);
    let length = |code: &[u8]| -> Option<usize> {
        match code {
            [0x0F, 0x1F, modrm, ..] if modrm & 0xC0 == 0x40 && modrm & 7 == 4 => Some(5),
            [0x0F, 0x05, ..] => Some(2),
            [0x4C, 0x8B, 0xD1, ..] => Some(3),
            [0xB8, ..] => Some(5),
            [0x90 | 0xC3 | 0xCC | 0x66, ..] => Some(1),
            _ => None,
        }
    };
    for name in ["GetThemeColor", "DrawThemeText", "DrawThemeBackground", "DrawThemeBackgroundEx", "#47"] {
        let import = match name.strip_prefix('#') {
            Some(ordinal) => ImportName::Ordinal(ordinal.parse().unwrap()),
            None => ImportName::ByName(name.into()),
        };
        let at = sysaddr::of_import(&ctx, &mut memory, "UxTheme.dll", &import).expect("the import's code");
        if (0x7000_0000..0x7100_0000).contains(&at) {
            memory.write_bytes(at, &Width::X64.thunk()).unwrap();
        }
        let code = memory.read_bytes(at, 32).unwrap();
        let mut taken = 0;
        while taken < 13 {
            taken += length(&code[taken..]).expect(name);
        }
        assert_eq!(taken, Width::X64.prologue().len(), "{name}");
        assert_eq!(length(&code), Some(5), "{name}");
        if name == "#47" {
            let named = ImportName::ByName("DrawThemeBackgroundEx".into());
            assert_eq!(sysaddr::of_import(&ctx, &mut memory, "UxTheme.dll", &named), Some(at));
        }
    }
}

#[test]
fn uxtheme_functions_have_one_address_and_ordinal_47_is_draw_theme_background_ex() {
    const PROGRAM: u32 = 0x7000_0000;
    const DYNAMIC: u32 = 0x7080_0000;
    const SLOTS: u32 = 0x0040_2000;
    for width in [Width::X86, Width::X64] {
        let (mut ctx, _) = x64();
        ctx.shared.borrow_mut().x64 = width != Width::X86;
        ctx.builtin = std::rc::Rc::new([("__dynamic_base".to_owned(), DYNAMIC)].into_iter().collect());
        let size = if width == Width::X86 { 4 } else { 8 };
        let mut memory = Calls::new(Sparse::new(size));
        let images = if width == Width::X86 { crate::kernel::memory::system_images32() } else { crate::kernel::memory::system_images64() };
        for (base, _, headers) in images {
            memory.write_bytes(base, &headers).unwrap();
        }
        memory.write_ptr(SLOTS, PROGRAM.into()).unwrap();
        ctx.shared.borrow_mut().sysaddr.imports.push(IatEntry {
            dll: "UxTheme.dll".into(),
            name: ImportName::ByName("DrawThemeBackground".into()),
            slot_va: SLOTS,
            thunk_va: PROGRAM,
        });
        sysaddr::note_thunks(&ctx);
        crate::win32::nt::ntdll_exports(&ctx, &mut memory);
        sysaddr::bind_imports(&ctx, &mut memory);
        let at = memory.read_ptr(SLOTS).unwrap() as u32;
        assert_eq!(sysaddr::of(&ctx, &mut memory, "UxTheme.dll", "DrawThemeBackground"), Some(at));
        let code = if (PROGRAM..DYNAMIC + 0x80_0000).contains(&at) { width.thunk().to_vec() } else { memory.read_bytes(at, 32).unwrap() };
        let made = detour(width, &code, at.into(), 0x40_1000, 0x50_0000).unwrap();
        assert!(made.patch.len() <= width.prologue().len());
        let first = sysaddr::of(&ctx, &mut memory, "UxTheme.dll", "DrawThemeBackgroundEx");
        assert!(first.is_some());
        assert_eq!(first, sysaddr::of(&ctx, &mut memory, "uxtheme.dll", "#47"));
    }
}

// ── From `user/activation_tests.rs` (#1080) ───────────────────────────────

#[test]
fn a_frame_change_that_leaves_the_client_area_sends_no_size_and_no_paint() {
    const FRAME_WINDOW: u32 = 0x00CF_0000;
    const PROGRAM_PROC: u32 = 0x40_9000;
    struct OrderProgram<'a> {
        ctx: &'a ApiContext,
        memory: Sparse,
        seen: Vec<(u32, u32, u32)>,
    }
    impl GuestMemory for OrderProgram<'_> {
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
            assert_eq!(func, PROGRAM_PROC);
            let (hwnd, msg, wparam, lparam) = (args[0], args[1], args[2], args[3]);
            match msg {
                WM_WINDOWPOSCHANGING | WM_WINDOWPOSCHANGED => {
                    let flags = self.memory.read_u32(lparam + 24).unwrap_or(0);
                    self.seen.push((hwnd, msg, flags));
                }
                WM_SIZE => self.seen.push((hwnd, msg, wparam)),
                _ => {}
            }
            Some(def_window_proc(self.ctx, self, hwnd, msg, wparam, lparam))
        }
    }
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.screen = (1024, 768);
        shared.gui.classes.push(GuestClass { name: "MirrorProbe".into(), wndproc: PROGRAM_PROC, ..Default::default() });
        shared.gui.windows.push(GuestWindow { hwnd: 0x10, class: "MirrorProbe".into(), style: WS_POPUP, wndproc: PROGRAM_PROC, visible: true, x: 100, y: 100, width: 400, height: 300, ..Default::default() });
        shared.gui.windows.push(GuestWindow { hwnd: 0x20, class: "MirrorProbe".into(), style: FRAME_WINDOW, wndproc: PROGRAM_PROC, visible: true, maximized: true, x: 520, y: 100, width: 200, height: 100, ..Default::default() });
        shared.gui.active_hwnd = 0x10;
        shared.gui.focus_hwnd = 0x10;
    }
    let mut program = OrderProgram { ctx: &ctx, memory: Sparse::new(4), seen: Vec::new() };
    set_window_pos(&ctx, &mut program, 0x20, 0, -8, -8, 1040, 744, 0x14);
    assert_eq!(program.seen.last(), Some(&(0x20, WM_SIZE, 2)));
    program.seen.clear();
    ctx.shared.borrow_mut().gui.window_mut(0x20).unwrap().update = Default::default();
    assert_eq!(super::set_window_theme(&ctx, &mut program, 0x20, Some("Explorer".into()), None), 0);
    assert_eq!(program.seen, [(0x20, WM_WINDOWPOSCHANGING, 0x37), (0x20, WM_WINDOWPOSCHANGED, 0x1837)]);
    assert!(ctx.shared.borrow().gui.window(0x20).unwrap().update.is_empty(), "no WM_PAINT to come");
    program.seen.clear();
    assert_eq!(super::set_window_theme(&ctx, &mut program, 0x20, None, None), 0);
    assert_eq!(program.seen, [(0x20, WM_WINDOWPOSCHANGING, 0x37), (0x20, WM_WINDOWPOSCHANGED, 0x1837)], "again");
    program.seen.clear();
    ctx.shared.borrow_mut().gui.window_mut(0x20).unwrap().style &= !0x00C0_0000;
    set_window_pos(&ctx, &mut program, 0x20, 0, 0, 0, 0, 0, 0x37);
    assert_eq!(program.seen.last(), Some(&(0x20, WM_SIZE, 2)));
    assert!(!ctx.shared.borrow().gui.window(0x20).unwrap().update.is_empty(), "repainted");
}

// ── From `user/pointer_tests.rs` (#493) ───────────────────────────────────

#[test]
fn get_theme_sys_font_gives_segoe_ui_9() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let out = crate::win32::dispatch_with_memory(&ctx, &mut memory, "UxTheme.dll", &ImportName::ByName("GetThemeSysFont".into()), &[0, 805, 0x4200], 0).unwrap().value;
    assert_eq!(out, 0);
    let lf = memory.read_bytes(0x4200, 92).unwrap();
    let units: Vec<u16> = lf[28..92].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
    let got = (i32::from_le_bytes(lf[0..4].try_into().unwrap()), u32::from_le_bytes(lf[16..20].try_into().unwrap()), String::from_utf16(&units).unwrap());
    assert_eq!(got, (-12, 400, "Segoe UI".to_string()));
}
