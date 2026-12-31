//! A class keeps its menu's name (#2709), against Windows' answers:
//! testdata/cls2709-windows.txt, the probe `cls2709.c`. The program's
//! WNDCLASS and its strings are overwritten once the class is registered,
//! as the probe does.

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
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::{guest_string, resource_module, Calls, Sparse};
use crate::win32::x64::{window_class, View};

const KEPT: &str = include_str!("../testdata/cls2709-windows.txt");
const MODULE: u32 = 0x40_0000;
const CLASS: u32 = 0x10_0000;
const NAME: u32 = 0x10_1000;
const MENU: u32 = 0x10_2000;
const INFO: u32 = 0x10_3000;
const ASKED: u32 = 0x10_4000;
const GCLP_MENUNAME: u32 = -8i32 as u32;

struct Program {
    ctx: ApiContext,
    memory: Calls,
    /// The module that registers and asks.
    module: u32,
}

impl Program {
    /// A program with one menu, NAMED2709, of one item.
    fn new(x64: bool) -> Self {
        let mut ctx = ApiContext::default();
        ctx.image_base = MODULE;
        ctx.shared.borrow_mut().x64 = x64;
        let mut memory = Calls::new(Sparse::new(if x64 { 8 } else { 4 }));
        // (Its window procedure answers 1: WM_NCCREATE goes on.)
        memory.result = 1;
        // A MENU template: version and offset 0, one item (MF_END), id 1.
        let mut menu = vec![0, 0, 0, 0, 0x80, 0, 1, 0];
        menu.extend(guest_string("W", "one"));
        resource_module(&mut memory, MODULE.into(), 4, "NAMED2709", &menu);
        Self { ctx, memory, module: MODULE }
    }

    fn call(&mut self, name: &str, args: &[u32]) -> u32 {
        let args = Args::narrow(args);
        SystemCalls::call(&self.ctx, &mut self.memory, "USER32.dll", &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}")).value as u32
    }

    fn put(&mut self, at: u32, function: &str, text: &str) -> u32 {
        self.memory.write_bytes(at, &guest_string(function, text)).unwrap();
        at
    }

    /// RegisterClass`way`(`class`, menu `menu`): the atom and the last
    /// error; what was given is overwritten then.
    fn register(&mut self, way: &str, class: &str, menu: &str, size: Option<u32>) -> (u32, u32) {
        let function = format!("RegisterClass{way}");
        let x64 = self.memory.ptr_size() == 8;
        let (layout, first) = window_class(way.starts_with("Ex"));
        let name = if class == "no" { 0 } else { self.put(NAME, &function, class) };
        let menu = match menu {
            "null" => 0,
            "#7" => 7,
            text => self.put(MENU, &function, text),
        };
        self.memory.write_bytes(CLASS, &[0; 80]).unwrap();
        let view = View::new(&mut self.memory, &layout, CLASS);
        if first == 1 {
            view.set(&mut self.memory, 0, size.unwrap_or(layout.size(x64)));
        }
        for (index, value) in [(1, 0x40_1000), (2, 8), (3, 12), (4, self.module), (8, menu), (9, name)] {
            view.set(&mut self.memory, first + index, value);
        }
        self.ctx.shared.borrow_mut().last_error = 0;
        let atom = self.call(&function, &[CLASS]);
        for at in [CLASS, NAME, MENU] {
            self.memory.write_bytes(at, &[b'x'; 80]).unwrap();
        }
        (atom, self.ctx.shared.borrow().last_error)
    }

    /// A menu's name as the probe prints it.
    fn shown(&mut self, at: u32, wide: bool) -> String {
        match at {
            0 => "null".into(),
            1..=0xFFFF => format!("#{at}"),
            _ if wide => format!("\"{}\"", String::from_utf16_lossy(&crate::win32::unicode::read_wstr(&mut self.memory, at))),
            _ => format!("\"{}\"", String::from_utf8_lossy(&crate::win32::read_cstr_at(&mut self.memory, at.into()))),
        }
    }

    /// GetClassInfo`way`'s menu name, class name, extra bytes, instance.
    fn info(&mut self, way: &str, class: &str) -> (u32, [u32; 4]) {
        let function = format!("GetClassInfo{way}");
        let asked = self.put(ASKED, &function, class);
        assert_ne!(self.call(&function, &[self.module, asked, INFO]), 0);
        let (layout, first) = window_class(way.starts_with("Ex"));
        let view = View::new(&mut self.memory, &layout, INFO);
        let mut field = |index: usize| view.get32(&mut self.memory, first + index);
        (field(8), [field(9), field(2), field(3), field(4)])
    }

    /// A window of the class: its menu's items (-1 for no menu).
    fn items(&mut self, class: &str) -> (u32, i32) {
        let asked = self.put(ASKED, "A", class);
        let hwnd = self.call("CreateWindowExA", &[0, asked, 0, 0x80CF_0000, 0, 0, 200, 100, 0, 0, MODULE, 0]);
        let shared = self.ctx.shared.borrow();
        let menu = shared.gui.window(hwnd).expect("a window").menu;
        (hwnd, shared.gui.menus.get(&menu).map_or(-1, |m| m.items.len() as i32))
    }
}

/// The text between `from` and `to` of a kept line.
fn between<'a>(line: &'a str, from: &str, to: &str) -> &'a str {
    let rest = &line[line.find(from).unwrap() + from.len()..];
    rest.find(to).map_or(rest, |end| &rest[..end])
}

#[test]
fn a_classs_menu_name_outlives_the_programs_copy() {
    for x64 in [false, true] {
        let mut p = Program::new(x64);
        let (mut class, mut hwnd) = (String::new(), 0);
        let mut checked = 0;
        for line in KEPT.lines().filter(|l| !l.starts_with('#') && !l.contains("cbSize ") || l.starts_with("  GetClassInfo")) {
            if let Some(rest) = line.strip_prefix("RegisterClass") {
                let Some((way, menu)) = rest.trim_end_matches(": 1").split_once(" menu ") else { continue };
                class = format!("{way}{menu}");
                assert_ne!(p.register(way, &class, menu, None).0, 0, "{line}");
            } else if line.starts_with("  a window") {
                let (window, items) = p.items(&class);
                hwnd = window;
                assert_eq!(items.to_string(), between(line, "menu items ", "\n"), "{class} (x64 {x64})");
            } else if let Some(rest) = line.strip_prefix("  GetClassInfo") {
                let way = between(rest, "", ":");
                for way in [way.to_string(), format!("Ex{way}")] {
                    let (menu, others) = p.info(&way, &class);
                    assert_eq!(p.shown(menu, way.ends_with('W')), between(line, " menu ", " same"), "{class} {way} (x64 {x64})");
                    assert_eq!(others, [ASKED, 8, 12, MODULE], "{class} {way}");
                    assert_eq!(p.info(&way, &class).0, menu, "the same address again");
                }
            } else {
                for (function, kept) in [("GetClassLongA", between(line, "menu ", " W ")), ("GetClassLongW", between(line, " W ", "\n"))] {
                    let menu = p.call(function, &[hwnd, GCLP_MENUNAME]);
                    assert_eq!(p.shown(menu, function.ends_with('W')), kept, "{class} (x64 {x64})");
                }
            }
            checked += 1;
        }
        assert!(checked > 25, "{checked}");
    }
}

/// SetClassLongPtr(GCLP_MENUNAME) copies as well; the name before is still
/// there to read, and the next window has the new menu (the probe's
/// SetClassLongPtr lines).
#[test]
fn a_classs_menu_name_is_set_as_a_copy() {
    for x64 in [false, true] {
        for way in ["A", "W"] {
            let mut p = Program::new(x64);
            assert_ne!(p.register("W", "Set", "MISSING2709", None).0, 0);
            let (hwnd, items) = p.items("Set");
            assert_eq!(items, -1, "the program has no such menu");
            let (set, get) = (format!("SetClassLong{way}"), format!("GetClassLong{way}"));
            let named = p.put(MENU, way, "NAMED2709");
            let before = p.call(&set, &[hwnd, GCLP_MENUNAME, named]);
            p.memory.write_bytes(MENU, &[b'x'; 80]).unwrap();
            assert_eq!(p.shown(before, way == "W"), "\"MISSING2709\"");
            let now = p.call(&get, &[hwnd, GCLP_MENUNAME]);
            assert_ne!(now, MENU, "a copy");
            assert_eq!(p.shown(now, way == "W"), "\"NAMED2709\"");
            assert_eq!(p.items("Set").1, 1);
            p.call(&set, &[hwnd, GCLP_MENUNAME, 7]);
            assert_eq!(p.call(&get, &[hwnd, GCLP_MENUNAME]), 7);
            assert_eq!(p.call(&set, &[hwnd, GCLP_MENUNAME, 0]), 7);
            assert_eq!(p.items("Set").1, -1);
        }
    }
}

/// A WNDCLASSEX of another size and a class with no name are refused, as
/// the kept lines say; UnregisterClass gives the copies back.
#[test]
fn a_wndclassex_of_another_size_or_with_no_name_is_refused() {
    for x64 in [false, true] {
        let mut p = Program::new(x64);
        let whole = window_class(true).0.size(x64);
        for line in KEPT.lines() {
            let (way, class, size) = match line.split_once(": ").map(|(asked, _)| asked) {
                Some("RegisterClassExW cbSize 0") => ("ExW", "sizes", 0),
                Some("RegisterClassExW cbSize plain 0") => ("ExW", "sizes", window_class(false).0.size(x64)),
                Some("RegisterClassExW cbSize ex -4") => ("ExW", "sizes", whole - 4),
                Some("RegisterClassExW cbSize ex 4") => ("ExW", "sizes", whole + 4),
                Some("RegisterClassExW cbSize ex 0") => ("ExW", "sizes", whole),
                Some("RegisterClassW no name") => ("W", "no", 0),
                Some("RegisterClassW empty name") => ("W", "", 0),
                _ => continue,
            };
            let kept = line.split_once(": ").unwrap().1;
            for way in [way.to_string(), way.replace('W', "A")] {
                let (atom, error) = p.register(&way, class, "null", Some(size));
                assert_eq!(format!("{} error {error}", u32::from(atom != 0)), kept, "{line} {way} (x64 {x64})");
                let name = p.put(NAME, "A", "sizes");
                p.call("UnregisterClassA", &[name, MODULE]);
            }
        }
    }
}

#[test]
fn two_modules_classes_of_one_name_have_a_menu_name_each() {
    // (#2709 with #2716: the class of the module that asks.)
    const DLL: u32 = 0x1000_0000;
    for x64 in [false, true] {
        for way in ["A", "W", "ExA", "ExW"] {
            let mut p = Program::new(x64);
            for (module, menu) in [(MODULE, "NAMED2709"), (DLL, "OTHER")] {
                p.module = module;
                assert_ne!(p.register(way, "Window", menu, None).0, 0, "{way} {menu}");
            }
            assert_eq!(p.register(way, "Window", "THIRD", None), (0, 1410), "{way}: the DLL has one");
            let told = |p: &mut Program, module: u32| {
                p.module = module;
                ["A", "W"].map(|asked| {
                    let menu = p.info(asked, "Window").0;
                    p.shown(menu, asked == "W")
                })
            };
            assert_eq!(told(&mut p, MODULE), ["\"NAMED2709\""; 2], "{way} (x64 {x64})");
            assert_eq!(told(&mut p, DLL), ["\"OTHER\""; 2], "{way} (x64 {x64})");
            let name = p.put(ASKED, "A", "Window");
            assert_eq!(p.call("UnregisterClassA", &[name, DLL]), 1);
            assert_eq!(told(&mut p, MODULE), ["\"NAMED2709\""; 2], "{way}: the program's stays");
        }
    }
}
