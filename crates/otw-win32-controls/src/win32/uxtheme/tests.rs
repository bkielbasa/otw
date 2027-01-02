#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::look::{self, Class};
use super::*;
use crate::win32::nt6::testing::Sparse;
use crate::win32::theme;

fn api(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, dll, &ImportName::ByName(name.into()), args, 0)
        .unwrap_or_else(|| panic!("{name} not handled"))
        .value
}

fn ux(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    api(ctx, memory, "UxTheme.dll", name, args)
}

fn wide(memory: &mut dyn GuestMemory, va: u32, text: &str) -> u32 {
    let units: Vec<u16> = text.encode_utf16().collect();
    unicode::write_wide(memory, va, &units, true);
    va
}

fn themed_ctx() -> ApiContext {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().uxtheme.themed = true;
    ctx
}

/// theme1080 (Server 2022 and 2025, #1080): a program whose manifest
/// names no comctl32 6 (LibreOffice's soffice.bin) still sees the visual
/// style on and opens theme data for every class, with a window or
/// without; GetThemeAppProperties says non-client and controls. Only
/// OTW's own controls draw classic there. (The header's calls ran right
/// to left, as MSVC evaluates printf's arguments: GetThemeAppProperties,
/// IsAppThemed, then IsThemeActive, which loads the theme: theme1082.)
#[test]
fn a_program_without_comctl32_6_still_opens_theme_data() {
    const WINDOWS: &str = include_str!("../testdata/theme1080-windows.txt");
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let header: Vec<&str> = WINDOWS.lines().nth(1).unwrap().split(' ').collect();
    assert_eq!(ux(&ctx, &mut memory, "GetThemeAppProperties", &[]), header[5].parse::<u32>().unwrap());
    assert_eq!(ux(&ctx, &mut memory, "IsAppThemed", &[]), header[3].parse::<u32>().unwrap());
    assert_eq!(ux(&ctx, &mut memory, "IsThemeActive", &[]), header[1].parse::<u32>().unwrap());
    let mut classes = 0;
    let mut last_theme = 0;
    for line in WINDOWS.lines() {
        if let Some(rest) = line.strip_prefix("  colours ") {
            let opened = theme_of(last_theme).unwrap();
            for item in rest.split(' ') {
                let (triple, answer) = item.split_once('=').unwrap();
                let mut nums = triple.split('/').map(|n| n.parse::<u32>().unwrap());
                let (part, state, property) = (nums.next().unwrap(), nums.next().unwrap(), nums.next().unwrap());
                let (want_hr, _) = answer.split_once(':').unwrap();
                // (On Server 2025 DarkMode_Explorer::BUTTON's check box has
                // white text in state 5; theme1080 was Server 2022, #2713.)
                if opened.name() == "DarkMode_Explorer::BUTTON" && (part, state, property) == (3, 5, 3803) {
                    continue;
                }
                memory.write_u32(0x300, 0xABCDEF).unwrap();
                let hr = ux(&ctx, &mut memory, "GetThemeColor", &[last_theme, part, state, property, 0x300]);
                if want_hr == "00000000" {
                    assert_eq!(hr, S_OK, "{} {item}", opened.name());
                } else {
                    assert_eq!((hr, memory.read_u32(0x300)), (u32::from_str_radix(want_hr, 16).unwrap(), Some(0xABCDEF)), "{} {item}", opened.name());
                }
            }
            continue;
        }
        let Some((name, rest)) = line.split_once(": null-window ") else { continue };
        let opens = !rest.starts_with("NULL");
        let list = wide(&mut memory, 0x100, name);
        last_theme = 0;
        for hwnd in [0, 0x50] {
            let theme = ux(&ctx, &mut memory, "OpenThemeData", &[hwnd, list]);
            assert_eq!(theme != 0, opens, "{name} (window {hwnd:#x})");
            last_theme = theme;
        }
        classes += 1;
    }
    assert_eq!(classes, 21);
    // A NULL handle: E_HANDLE, the colour left as it was.
    let _ = memory.write_u32(0x300, 0xABCDEF);
    assert_eq!(ux(&ctx, &mut memory, "GetThemeColor", &[0, 0, 0, 3802, 0x300]), E_HANDLE);
    assert_eq!(memory.read_u32(0x300), Some(0xABCDEF));
    // OTW's controls stay classic there; IsAppThemed says the theme is
    // loaded (IsThemeActive and OpenThemeData loaded it, theme1082).
    assert_eq!(ux(&ctx, &mut memory, "IsAppThemed", &[]), 1);
    assert!(!ctx.shared.borrow().uxtheme.window_themed(0x50));
    let theme_name = ux(&ctx, &mut memory, "GetCurrentThemeName", &[0x200, 260, 0, 0, 0, 0]);
    assert_eq!(theme_name, S_OK);

    // With comctl32 6 the same: 0 until the theme is loaded, and
    // non-client and controls (what WinForms' VisualStyleRenderer.IsSupported
    // asks), as Windows (theme1082).
    let ctx = themed_ctx();
    assert_eq!(ux(&ctx, &mut memory, "IsAppThemed", &[]), 0);
    assert_eq!(ux(&ctx, &mut memory, "IsThemeActive", &[]), 1);
    assert_eq!(ux(&ctx, &mut memory, "IsAppThemed", &[]), 1);
    assert_eq!(ux(&ctx, &mut memory, "GetThemeAppProperties", &[]), 3);
    let button = wide(&mut memory, 0x100, "BUTTON");
    assert_eq!(ux(&ctx, &mut memory, "OpenThemeData", &[0, button]), handle(Class::Button));
}

#[test]
fn theme_handles_name_the_first_class_of_the_list_the_style_has() {
    let ctx = themed_ctx();
    let mut memory = Sparse::new(4);
    let list = wide(&mut memory, 0x100, "Explorer::TreeView;TreeView");
    let theme = ux(&ctx, &mut memory, "OpenThemeData", &[0x1234, list]);
    assert_eq!(class_of(theme), Some(Class::TreeView));
    assert_eq!(ux(&ctx, &mut memory, "GetWindowTheme", &[0x1234]), theme);
    let list = wide(&mut memory, 0x100, "NoSuchClass;Edit");
    assert_eq!(class_of(ux(&ctx, &mut memory, "OpenThemeDataEx", &[0, list, 0])), Some(Class::Edit));
    let list = wide(&mut memory, 0x100, "NoSuchClass");
    assert_eq!(ux(&ctx, &mut memory, "OpenThemeData", &[0, list]), 0);
    assert_eq!(ctx.shared.borrow().last_error, 1168);
    for class in look::CLASSES {
        assert_eq!(class_of(handle(class)), Some(class));
    }
    assert_eq!(class_of(0), None);
    assert_eq!(class_of(HANDLE_BASE + 1000), None);
    assert_eq!(ux(&ctx, &mut memory, "CloseThemeData", &[theme]), S_OK);
}

/// Windows a unit test's SetWindowTheme can name: a top-level one at
/// 0x50, another at 0x60 and a child of the first at 0x70.
fn some_windows(ctx: &ApiContext) {
    let gui = &mut ctx.shared.borrow_mut().gui;
    gui.windows.push(crate::win32::GuestWindow { hwnd: 0x50, ..Default::default() });
    gui.windows.push(crate::win32::GuestWindow { hwnd: 0x60, ..Default::default() });
    gui.windows.push(crate::win32::GuestWindow { hwnd: 0x70, parent: 0x50, style: crate::win32::user::WS_CHILD, ..Default::default() });
}

#[test]
fn set_window_theme_with_empty_names_and_app_properties_turn_theming_off() {
    let ctx = themed_ctx();
    some_windows(&ctx);
    let mut memory = Sparse::new(4);
    let list = wide(&mut memory, 0x100, "BUTTON");
    let empty = wide(&mut memory, 0x180, "");
    let explorer = wide(&mut memory, 0x190, "Explorer");
    assert_eq!(ux(&ctx, &mut memory, "SetWindowTheme", &[0x50, empty, empty]), S_OK);
    assert_eq!(ux(&ctx, &mut memory, "OpenThemeData", &[0x50, list]), 0, "themed off");
    assert_ne!(ux(&ctx, &mut memory, "OpenThemeData", &[0x60, list]), 0, "another window");
    ux(&ctx, &mut memory, "SetWindowTheme", &[0x50, explorer, 0]);
    assert_ne!(ux(&ctx, &mut memory, "OpenThemeData", &[0x50, list]), 0, "on again");
    ux(&ctx, &mut memory, "SetThemeAppProperties", &[1]);
    assert_eq!(ux(&ctx, &mut memory, "GetThemeAppProperties", &[]), 1);
    assert_eq!(ux(&ctx, &mut memory, "OpenThemeData", &[0, list]), 0, "controls not allowed");
}

/// SetWindowTheme replayed call by call from Windows (#1046,
/// scripts/windows-oracle/theme488b.c "settheme", Server 2022; Server
/// 2025 answered the same): its result, whether the window was sent
/// WM_THEMECHANGED (wParam -1, lParam 0x80000001) and nothing to its
/// children, GetWindowTheme after it, and what the window's
/// OpenThemeData(hwnd, "TreeView") and (hwnd, "Button") then open: no
/// theme after an empty sub-id list, the sub-id list's class for any
/// class asked.
#[test]
fn set_window_theme_replays_windows() {
    const SETTHEME: &str = include_str!("../testdata/theme488b-settheme-windows.txt");
    let ctx = themed_ctx();
    some_windows(&ctx);
    let mut memory = Sparse::new(4);
    let (top, child) = (0x50, 0x70);
    let tree = wide(&mut memory, 0x100, "TreeView");
    let button = wide(&mut memory, 0x140, "Button");
    // A window that opened a theme first.
    assert_ne!(ux(&ctx, &mut memory, "OpenThemeData", &[top, button]), 0);
    let parts = |ctx: &ApiContext, memory: &mut Sparse, theme: u32| -> u32 {
        (0..16).filter(|&part| ux(ctx, memory, "IsThemePartDefined", &[theme, part, 0]) != 0).fold(0, |bits, part| bits | 1 << part)
    };
    let mut messages = Vec::new();
    let mut calls = 0;
    let mut lines = SETTHEME.lines();
    while let Some(line) = lines.next() {
        if let Some(rest) = line.strip_prefix("  [") {
            if rest.contains(" msg 0x31a ") {
                assert!(rest.ends_with("wp=0xffffffffffffffff lp=0x80000001"), "{line}");
                messages.push(rest.split(']').next().unwrap().to_string());
            }
            continue;
        }
        let Some(call) = line.strip_prefix("SetWindowTheme ") else { continue };
        let (label, hr) = call.rsplit_once(" = ").unwrap();
        let (what, names) = label.split_once(" (").unwrap();
        let (app, ids) = names.trim_end_matches(')').split_once(", ").unwrap();
        let mut name = |text: &str, at: u32| match text {
            "NULL" => 0,
            quoted => wide(&mut memory, at, quoted.trim_matches('"')),
        };
        let (app, ids) = (name(app, 0x200), name(ids, 0x280));
        let hwnd = match what.trim_end_matches(" again") {
            "top" => top,
            "child" => child,
            "null" => 0,
            "desktop" => crate::win32::user::DESKTOP_HWND,
            _ => 0x7_7770,
        };
        ctx.shared.borrow_mut().ext.get_mut::<super::UxThemeExt>().sent.clear();
        let got = ux(&ctx, &mut memory, "SetWindowTheme", &[hwnd, app, ids]);
        assert_eq!(got, number(hr) as u32, "{line}");
        let sent: Vec<(u32, u32, u32, u32)> = core::mem::take(&mut ctx.shared.borrow_mut().ext.get_mut::<super::UxThemeExt>().sent);
        let want: Vec<(u32, u32, u32, u32)> =
            messages.drain(..).map(|_| (hwnd, WM_THEMECHANGED, SET_WINDOW_THEME_WPARAM, SET_WINDOW_THEME_LPARAM)).collect();
        assert_eq!(sent, want, "{line}");
        // "  window theme before=B after=A; TreeView opens=T parts=P;
        // Button opens=U parts=Q; ..."
        // (Messages posted after it: the frame's, from DWM.)
        let after = lines.by_ref().find(|l| l.starts_with("  window theme")).unwrap();
        let value = |key: &str| number(after.split(key).nth(1).unwrap().split([';', ' ']).next().unwrap());
        if got == S_OK && hwnd != child {
            assert_eq!(ux(&ctx, &mut memory, "GetWindowTheme", &[hwnd]), 0, "the window's theme is dropped: {line}");
        }
        for (list, opens, parts_key) in [(tree, "TreeView opens=", "TreeView opens=1 parts="), (button, "Button opens=", "Button opens=1 parts=")] {
            if hwnd == 0x7_7770 {
                continue; // (OTW opens themes for windows it does not know)
            }
            let theme = ux(&ctx, &mut memory, "OpenThemeData", &[hwnd, list]);
            assert_eq!(u64::from(theme != 0), value(opens), "{line}: {after}");
            if theme != 0 {
                // (A sub-application's variant has its own parts, #1047.)
                assert_eq!(parts(&ctx, &mut memory, theme), value(parts_key) as u32, "{line}: {after}");
            }
        }
        calls += 1;
    }
    assert_eq!(calls, 19);
}

#[test]
fn manifests_naming_common_controls_6_turn_visual_styles_on() {
    let v6 = r#"<?xml version="1.0"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <dependency><dependentAssembly>
    <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0"
       processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
  </dependentAssembly></dependency>
</assembly>"#;
    assert!(manifest_uses_common_controls_6(v6));
    assert!(manifest_uses_common_controls_6(&v6.replace("version=\"6.0.0.0\"", "version='6.0.0.0'")));
    // The name after the version, any case.
    assert!(manifest_uses_common_controls_6(
        "<assemblyIdentity version=\"6.0.0.0\" type=\"win32\" name=\"microsoft.windows.COMMON-CONTROLS\"/>"
    ));
    assert!(!manifest_uses_common_controls_6(&v6.replace("6.0.0.0", "5.82.0.0")));
    assert!(!manifest_uses_common_controls_6("<assembly><trustInfo/></assembly>"));
    assert!(!manifest_uses_common_controls_6(""));
}

/// A module image at `base` with one RT_MANIFEST resource, `id`.
pub(super) fn module_with_manifest(memory: &mut dyn GuestMemory, base: u32, id: u32, manifest: &str) {
    memory.write_bytes(base, b"MZ").unwrap();
    memory.write_u32(base + 0x3C, 0x40).unwrap();
    memory.write_bytes(base + 0x40, b"PE\0\0").unwrap();
    let optional = base + 0x40 + 24;
    memory.write_bytes(optional, &0x10Bu16.to_le_bytes()).unwrap();
    memory.write_u32(optional + 92, 16).unwrap(); // NumberOfRvaAndSizes
    memory.write_u32(optional + 96 + 16, 0x1000).unwrap(); // the resource directory
    memory.write_u32(optional + 96 + 20, 0x200).unwrap();
    let root = base + 0x1000;
    // Three levels, one id entry each: type 24, name `id`, language.
    let directory = |memory: &mut dyn GuestMemory, at: u32, id: u32, next: u32| {
        memory.write_bytes(at, &[0u8; 12]).unwrap();
        memory.write_bytes(at + 12, &[0, 0, 1, 0]).unwrap();
        memory.write_u32(at + 16, id).unwrap();
        memory.write_u32(at + 20, next).unwrap();
    };
    directory(memory, root, 24, 0x8000_0018);
    directory(memory, root + 0x18, id, 0x8000_0030);
    directory(memory, root + 0x30, 0x409, 0x48);
    memory.write_u32(root + 0x48, 0x1100).unwrap();
    memory.write_u32(root + 0x4C, manifest.len() as u32).unwrap();
    memory.write_bytes(base + 0x1100, manifest.as_bytes()).unwrap();
}

#[test]
fn enable_visual_styles_activation_context_themes_the_program() {
    // Windows Forms' EnableVisualStyles: CreateActCtxW with its module's
    // manifest resource #101 (ACTCTX_FLAG_HMODULE_VALID |
    // ACTCTX_FLAG_RESOURCE_NAME_VALID); 32- and 64-bit ACTCTX layouts.
    let v6 = "<assembly><dependency><dependentAssembly><assemblyIdentity name=\"Microsoft.Windows.Common-Controls\" version=\"6.0.0.0\"/></dependentAssembly></dependency></assembly>";
    for x64 in [false, true] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        let mut memory = Sparse::new(if x64 { 8 } else { 4 });
        module_with_manifest(&mut memory, 0x40_0000, 101, v6);
        let actctx = 0x100;
        memory.write_u32(actctx, if x64 { 56 } else { 32 }).unwrap();
        memory.write_u32(actctx + 4, 0x88).unwrap();
        let (resource, module) = if x64 { (32, 48) } else { (20, 28) };
        memory.write_u32(actctx + resource, 101).unwrap();
        memory.write_u32(actctx + module, 0x40_0000).unwrap();
        assert!(!themed(&ctx));
        let handle = api(&ctx, &mut memory, "KERNEL32.dll", "CreateActCtxW", &[actctx]);
        assert_eq!(handle, crate::win32::sxs::FIRST_HANDLE, "x64 {x64}");
        assert!(themed(&ctx), "x64 {x64}");
    }
    // Another manifest: a context too, and no theme.
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    module_with_manifest(&mut memory, 0x40_0000, 2, "<assembly><trustInfo/></assembly>");
    memory.write_u32(0x100, 32).unwrap();
    memory.write_u32(0x104, 0x88).unwrap();
    memory.write_u32(0x100 + 20, 2).unwrap();
    memory.write_u32(0x100 + 28, 0x40_0000).unwrap();
    assert_eq!(api(&ctx, &mut memory, "KERNEL32.dll", "CreateActCtxW", &[0x100]), crate::win32::sxs::FIRST_HANDLE);
    assert!(!themed(&ctx));
}

#[test]
fn an_activation_context_of_a_manifest_file_themes_the_program() {
    // CreateActCtxA(lpSource = a .manifest file on drive C:, no resource):
    // the file's text is the manifest. (WinForms on the .NET Framework
    // names System.Windows.Forms.dll and resource 101: the same, read
    // from the PE file's RT_MANIFEST.)
    let root = crate::win32::crt::TestDir::drive("uxtheme-actctx");
    std::fs::write(root.join("app.manifest"), "<assembly><dependency><dependentAssembly><assemblyIdentity type=\"win32\" name=\"Microsoft.Windows.Common-Controls\" version=\"6.0.0.0\"/></dependentAssembly></dependency></assembly>").unwrap();
    std::fs::write(root.join("other.manifest"), "<assembly><trustInfo/></assembly>").unwrap();
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let first = crate::win32::sxs::FIRST_HANDLE;
    for (file, made, themed) in [("C:\\other.manifest", first, false), ("C:\\missing.manifest", u32::MAX, false), ("C:\\app.manifest", first + 1, true)] {
        memory.write_bytes(0x200, file.as_bytes()).unwrap();
        memory.write_bytes(0x200 + file.len() as u32, &[0]).unwrap();
        memory.write_u32(0x100, 32).unwrap();
        memory.write_u32(0x104, 0).unwrap();
        memory.write_u32(0x108, 0x200).unwrap();
        let handle = api(&ctx, &mut memory, "KERNEL32.dll", "CreateActCtxA", &[0x100]);
        assert_eq!(handle, made, "{file}");
        assert_eq!(super::themed(&ctx), themed, "{file}");
    }
}

#[test]
fn parts_states_and_properties_answer_from_the_style() {
    let ctx = themed_ctx();
    let mut memory = Sparse::new(4);
    let button = handle(Class::Button);
    assert_eq!(ux(&ctx, &mut memory, "IsThemePartDefined", &[button, 1, 0]), 1);
    assert_eq!(ux(&ctx, &mut memory, "IsThemePartDefined", &[button, 3, 0]), 1);
    assert_eq!(ux(&ctx, &mut memory, "IsThemePartDefined", &[button, 40, 0]), 0);
    assert_eq!(ux(&ctx, &mut memory, "IsThemePartDefined", &[0, 1, 0]), 0, "not a theme");
    assert_eq!(ux(&ctx, &mut memory, "IsThemeBackgroundPartiallyTransparent", &[button, 1, 1]), 1, "rounded");
    assert_eq!(ux(&ctx, &mut memory, "IsThemeBackgroundPartiallyTransparent", &[handle(Class::Edit), 1, 1]), 0);
    // Colours: COLORREFs.
    assert_eq!(ux(&ctx, &mut memory, "GetThemeColor", &[button, 1, 4, tmt::TEXTCOLOR, 0x200]), S_OK);
    assert_eq!(memory.read_u32(0x200), Some(gfx::rgb_to_colorref(look::INK_DISABLED)));
    assert_eq!(ux(&ctx, &mut memory, "GetThemeColor", &[button, 1, 2, tmt::BORDERCOLOR, 0x200]), E_PROP_ID_UNSUPPORTED);
    assert_eq!(ux(&ctx, &mut memory, "GetThemeColor", &[handle(Class::Edit), 1, 3, tmt::BORDERCOLOR, 0x200]), S_OK);
    assert_eq!(memory.read_u32(0x200), Some(gfx::rgb_to_colorref(theme::accent())));
    assert_eq!(ux(&ctx, &mut memory, "GetThemeColor", &[button, 1, 1, 9999, 0x200]), E_PROP_ID_UNSUPPORTED);
    assert_eq!(ux(&ctx, &mut memory, "GetThemeColor", &[0x10, 1, 1, tmt::TEXTCOLOR, 0x200]), E_HANDLE);
    // Sizes: a check box's own size, a push button as large as drawn.
    gdi::write_rect(&mut memory, 0x300, Rect::new(0, 0, 75, 23));
    assert_eq!(ux(&ctx, &mut memory, "GetThemePartSize", &[button, 0, 3, 1, 0, 1, 0x200]), S_OK);
    assert_eq!((memory.read_u32(0x200), memory.read_u32(0x204)), (Some(13), Some(13)));
    assert_eq!(ux(&ctx, &mut memory, "GetThemePartSize", &[button, 0, 1, 1, 0x300, 2, 0x200]), S_OK);
    assert_eq!((memory.read_u32(0x200), memory.read_u32(0x204)), (Some(75), Some(23)));
    assert_eq!(ux(&ctx, &mut memory, "GetThemePartSize", &[button, 0, 1, 1, 0, 0, 0x200]), S_OK);
    assert_eq!((memory.read_u32(0x200), memory.read_u32(0x204)), (Some(6), Some(6)), "TS_MIN: the margins");
    // Margins and the content rectangle.
    assert_eq!(ux(&ctx, &mut memory, "GetThemeMargins", &[button, 0, 1, 1, tmt::CONTENTMARGINS, 0, 0x200]), S_OK);
    assert_eq!(memory.read_bytes(0x200, 16).unwrap(), [3u32, 3, 3, 3].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
    assert_eq!(ux(&ctx, &mut memory, "GetThemeBackgroundContentRect", &[button, 0, 1, 1, 0x300, 0x400]), S_OK);
    assert_eq!(gdi::read_rect(&mut memory, 0x400), Some(Rect::new(3, 3, 72, 20)));
    assert_eq!(ux(&ctx, &mut memory, "GetThemeBackgroundExtent", &[button, 0, 1, 1, 0x400, 0x500]), S_OK);
    assert_eq!(gdi::read_rect(&mut memory, 0x500), Some(Rect::new(0, 0, 75, 23)));
    // Ints, enums, bools.
    let progress = handle(Class::Progress);
    assert_eq!(ux(&ctx, &mut memory, "GetThemeInt", &[progress, 3, 1, tmt::PROGRESSCHUNKSIZE, 0x200]), S_OK);
    assert_eq!(memory.read_u32(0x200), Some(8));
    assert_eq!(ux(&ctx, &mut memory, "GetThemeInt", &[button, 1, 1, tmt::BORDERSIZE, 0x200]), S_OK);
    assert_eq!(memory.read_u32(0x200), Some(1));
    assert_eq!(ux(&ctx, &mut memory, "GetThemeMetric", &[button, 0, 1, 1, tmt::BORDERSIZE, 0x200]), S_OK);
    assert_eq!(ux(&ctx, &mut memory, "GetThemeEnumValue", &[button, 1, 1, tmt::BGTYPE, 0x200]), S_OK);
    assert_eq!(memory.read_u32(0x200), Some(1), "BT_BORDERFILL");
    assert_eq!(ux(&ctx, &mut memory, "GetThemeBool", &[button, 4, 1, tmt::BORDERONLY, 0x200]), S_OK);
    assert_eq!(memory.read_u32(0x200), Some(1), "a group box is a border");
    assert_eq!(ux(&ctx, &mut memory, "GetThemePropertyOrigin", &[button, 1, 1, tmt::TEXTCOLOR, 0x200]), S_OK);
    assert_eq!(memory.read_u32(0x200), Some(2), "PO_PART");
    assert_eq!(ux(&ctx, &mut memory, "GetThemeFont", &[button, 0, 1, 1, 210, 0x200]), E_PROP_ID_UNSUPPORTED, "the DC's font");
    // The system's colours and sizes through the theme.
    assert_eq!(ux(&ctx, &mut memory, "GetThemeSysColor", &[button, 15]), gfx::rgb_to_colorref(gdi::sys_color(15)));
    assert_eq!(ux(&ctx, &mut memory, "GetThemeSysBool", &[button, 1001]), 0);
}

#[test]
fn hit_tests_and_regions_cover_the_rectangle() {
    let ctx = themed_ctx();
    let mut memory = Sparse::new(4);
    let button = handle(Class::Button);
    gdi::write_rect(&mut memory, 0x300, Rect::new(10, 10, 50, 30));
    assert_eq!(ux(&ctx, &mut memory, "HitTestThemeBackground", &[button, 0, 1, 1, 0, 0x300, 0, 20, 20, 0x200]), S_OK);
    assert_eq!(memory.read_bytes(0x200, 2), Some(vec![1, 0]), "HTCLIENT");
    ux(&ctx, &mut memory, "HitTestThemeBackground", &[button, 0, 1, 1, 0, 0x300, 0, 5, 20, 0x200]);
    assert_eq!(memory.read_bytes(0x200, 2), Some(vec![0, 0]), "HTNOWHERE");
    assert_eq!(ux(&ctx, &mut memory, "GetThemeBackgroundRegion", &[button, 0, 1, 1, 0x300, 0x200]), S_OK);
    assert_ne!(memory.read_u32(0x200), Some(0));
}

#[test]
fn theme_names_and_documentation() {
    let ctx = themed_ctx();
    let mut memory = Sparse::new(4);
    assert_eq!(ux(&ctx, &mut memory, "GetCurrentThemeName", &[0x200, 260, 0x600, 64, 0x700, 64]), S_OK);
    assert_eq!(String::from_utf16_lossy(&unicode::read_wstr(&mut memory, 0x200)), THEME_FILE);
    assert_eq!(String::from_utf16_lossy(&unicode::read_wstr(&mut memory, 0x600)), "NormalColor");
    assert_eq!(String::from_utf16_lossy(&unicode::read_wstr(&mut memory, 0x700)), "NormalSize");
    assert_eq!(ux(&ctx, &mut memory, "GetCurrentThemeName", &[0x200, 5, 0, 0, 0, 0]), E_INSUFFICIENT_BUFFER);
    let file = wide(&mut memory, 0x800, THEME_FILE);
    let property = wide(&mut memory, 0x900, "DisplayName");
    assert_eq!(ux(&ctx, &mut memory, "GetThemeDocumentationProperty", &[file, property, 0xA00, 64]), S_OK);
    assert_eq!(String::from_utf16_lossy(&unicode::read_wstr(&mut memory, 0xA00)), DISPLAY_NAME);
    let property = wide(&mut memory, 0x900, "NoSuch");
    assert_eq!(ux(&ctx, &mut memory, "GetThemeDocumentationProperty", &[file, property, 0xA00, 64]), E_PROP_ID_UNSUPPORTED);
}

/// #480, #58: WPF picks its styles by the theme's file name and colour
/// scheme (SystemResources: IsThemeActive, then GetCurrentThemeName): the
/// stem "Aero" with "NormalColor" is Aero2 on Windows 8 and later, what
/// ILSpy is drawn in; any other name would be the classic styles.
#[test]
fn wpf_is_told_the_theme_is_aero_in_its_normal_colour() {
    let ctx = themed_ctx();
    let mut memory = Sparse::new(4);
    assert_eq!(ux(&ctx, &mut memory, "IsThemeActive", &[]), 1);
    assert_eq!(ux(&ctx, &mut memory, "GetCurrentThemeName", &[0x200, 260, 0x600, 260, 0, 0]), S_OK, "no size name asked for");
    let file = String::from_utf16_lossy(&unicode::read_wstr(&mut memory, 0x200));
    let stem = file.rsplit('\\').next().and_then(|name| name.strip_suffix(".msstyles"));
    assert_eq!(stem, Some("Aero"), "{file}");
    assert_eq!(String::from_utf16_lossy(&unicode::read_wstr(&mut memory, 0x600)), "NormalColor");
}

/// A memory DC with a 40x30 top-down 32-bit DIB section; its bits' VA.
fn dib_dc(ctx: &ApiContext, memory: &mut Sparse) -> (u32, u32) {
    let header: Vec<u8> = [40u32, 40, (-30i32) as u32]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .chain([1u16, 32].iter().flat_map(|v| v.to_le_bytes()))
        .chain([0u8; 24])
        .collect();
    memory.write_bytes(0x1000, &header).unwrap();
    let dc = api(ctx, memory, "GDI32.dll", "CreateCompatibleDC", &[0]);
    let section = api(ctx, memory, "GDI32.dll", "CreateDIBSection", &[dc, 0x1000, 0, 0x1100, 0, 0]);
    api(ctx, memory, "GDI32.dll", "SelectObject", &[dc, section]);
    let bits = memory.read_u32(0x1100).unwrap();
    (dc, bits)
}

fn pixel(memory: &mut Sparse, bits: u32, x: u32, y: u32) -> u32 {
    memory.read_u32(bits + (y * 40 + x) * 4).unwrap() & 0xFF_FFFF
}

#[test]
fn draw_theme_background_paints_the_part_into_a_dc_within_its_clip() {
    let ctx = themed_ctx();
    let mut memory = Sparse::new(4);
    let (dc, bits) = dib_dc(&ctx, &mut memory);
    gdi::write_rect(&mut memory, 0x300, Rect::new(5, 5, 35, 25));
    let button = handle(Class::Button);
    assert_eq!(ux(&ctx, &mut memory, "DrawThemeBackground", &[button, dc, 1, 1, 0x300, 0]), S_OK);
    assert_eq!(pixel(&mut memory, bits, 20, 15), look::FACE);
    assert_eq!(pixel(&mut memory, bits, 20, 5), look::LINE);
    assert_eq!(pixel(&mut memory, bits, 20, 4), 0, "outside");
    // A clip rectangle: the left half only, pressed.
    gdi::write_rect(&mut memory, 0x310, Rect::new(0, 0, 20, 30));
    ux(&ctx, &mut memory, "DrawThemeBackground", &[button, dc, 1, 3, 0x300, 0x310]);
    assert_eq!(pixel(&mut memory, bits, 10, 15), look::FACE_PRESSED);
    assert_eq!(pixel(&mut memory, bits, 25, 15), look::FACE, "clipped");
    // DrawThemeBackgroundEx with DTBGOPTS's clip.
    memory.write_u32(0x320, 24).unwrap();
    memory.write_u32(0x324, 1).unwrap();
    gdi::write_rect(&mut memory, 0x328, Rect::new(20, 0, 40, 30));
    ux(&ctx, &mut memory, "DrawThemeBackgroundEx", &[button, dc, 1, 2, 0x300, 0x320]);
    assert_eq!(pixel(&mut memory, bits, 25, 15), look::FACE_HOT);
    assert_eq!(pixel(&mut memory, bits, 10, 15), look::FACE_PRESSED, "clipped");
    // A checked check box.
    gdi::write_rect(&mut memory, 0x300, Rect::new(0, 0, 13, 13));
    ux(&ctx, &mut memory, "DrawThemeBackground", &[button, dc, 3, 5, 0x300, 0]);
    assert_eq!(pixel(&mut memory, bits, 1, 1), theme::accent_strong());
    // A part the style lacks draws nothing.
    assert_eq!(ux(&ctx, &mut memory, "DrawThemeBackground", &[button, dc, 40, 1, 0x300, 0]), E_PROP_ID_UNSUPPORTED);
}

/// #1957: the list view's group header (LVP_GROUPHEADER) in each state
/// as Windows Server 2022 draws it on white (`lvgroup1957.c`, run
/// 51646767007): its corner, the pixel one in from it and its centre.
/// Total Commander draws its file panels' cursor as state 12 ("corner=
/// 99d1ff in1=cce8ff center=cce8ff"); OTW drew nothing for any state, and
/// the cursor did not show.
#[test]
fn the_list_views_group_header_draws_as_windows_server_2022() {
    const WINDOWS: &str = include_str!("../testdata/lvgroup1957-2022-windows.txt");
    let ctx = themed_ctx();
    let mut memory = Sparse::new(4);
    let (dc, bits) = dib_dc(&ctx, &mut memory);
    gdi::write_rect(&mut memory, 0x300, Rect::new(0, 0, 40, 17));
    let list_view = handle(Class::ListView);
    let mut states = 0;
    for line in WINDOWS.lines().filter(|l| l.starts_with("part=6 ")) {
        let value = |name: &str| line.split_whitespace().find_map(|f| f.strip_prefix(&format!("{name}="))).unwrap().to_string();
        let state: u32 = value("state").parse().unwrap();
        for y in 0..30 {
            for x in 0..40 {
                memory.write_u32(bits + (y * 40 + x) * 4, 0xFF_FFFF).unwrap();
            }
        }
        ux(&ctx, &mut memory, "DrawThemeBackground", &[list_view, dc, 6, state, 0x300, 0]);
        let seen = [pixel(&mut memory, bits, 0, 0), pixel(&mut memory, bits, 1, 1), pixel(&mut memory, bits, 20, 8)].map(|p| format!("{p:06x}"));
        assert_eq!(seen, [value("corner"), value("in1"), value("center")], "state {state}");
        states += 1;
    }
    assert_eq!(states, 16);
}

#[test]
fn theme_text_goes_through_gdi_in_the_parts_colour() {
    let ctx = themed_ctx();
    let mut memory = Sparse::new(4);
    let (dc, bits) = dib_dc(&ctx, &mut memory);
    let fill = api(&ctx, &mut memory, "GDI32.dll", "GetStockObject", &[0]); // WHITE_BRUSH
    gdi::write_rect(&mut memory, 0x300, Rect::new(0, 0, 40, 30));
    api(&ctx, &mut memory, "USER32.dll", "FillRect", &[dc, 0x300, fill]);
    api(&ctx, &mut memory, "GDI32.dll", "SetTextColor", &[dc, 0x0000FF]);
    let text = wide(&mut memory, 0x400, "WW");
    let tab = handle(Class::Tooltip);
    // DT_CENTER | DT_VCENTER | DT_SINGLELINE
    assert_eq!(ux(&ctx, &mut memory, "DrawThemeText", &[tab, dc, 1, 1, text, u32::MAX, 0x25, 0, 0x300]), S_OK);
    let colours: Vec<u32> = (0..30).flat_map(|y| (0..40).map(move |x| (x, y))).map(|(x, y)| pixel(&mut memory, bits, x, y)).collect();
    // (ClearType, #1766: a stroke thinner than a pixel and a half covers
    // no pixel's three subpixels whole, so the darkest pixels are the
    // text colour blended per channel; each within half the way of it.)
    let off = |c: u32, t: u32| (0..3).map(|i| ((c >> (8 * i)) & 0xFF).abs_diff((t >> (8 * i)) & 0xFF)).max().unwrap();
    assert!(colours.iter().any(|&c| off(c, theme::text()) < 0x80), "the tooltip's text colour");
    assert!(!colours.contains(&0xFF0000), "not the DC's");
    assert_eq!(api(&ctx, &mut memory, "GDI32.dll", "GetTextColor", &[dc]), 0x0000FF, "the DC's colour is back");
    // Measuring.
    gdi::write_rect(&mut memory, 0x500, Rect::new(0, 0, 0, 0));
    assert_eq!(ux(&ctx, &mut memory, "GetThemeTextExtent", &[tab, dc, 1, 1, text, u32::MAX, 0x20, 0, 0x600]), S_OK);
    let extent = gdi::read_rect(&mut memory, 0x600).unwrap();
    assert!(extent.width() > 5 && extent.height() > 5, "{extent:?}");
}

// ── Dark mode by ordinal (#1029) ────────────────────────────────────────

/// What Windows measured (scripts/windows-oracle/theme488.c): Server 2022
/// kept whole, Server 2025's ShouldAppsUseDarkMode lines as notes.
const WINDOWS_2022: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/theme488-windows.txt");
const WINDOWS_2025: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/theme488-windows2025.txt");

/// A `name=value` field of a line, as a number (`0x..` or decimal).
fn field(line: &str, name: &str) -> u64 {
    let text = line.split_whitespace().find_map(|w| w.strip_prefix(name).and_then(|w| w.strip_prefix('='))).unwrap_or_else(|| panic!("{name} in {line}"));
    match text.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16).unwrap(),
        None => text.parse().unwrap(),
    }
}

/// A number as the probes print it: `0x..` or decimal.
fn number(text: &str) -> u64 {
    match text.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16).unwrap(),
        None => text.parse().unwrap(),
    }
}

/// A BOOL the functions return in AL only (the rest of RAX is whatever
/// was there).
fn al(value: u64) -> u32 {
    u32::from(value & 0xFF != 0)
}

fn ordinal(ctx: &ApiContext, memory: &mut dyn GuestMemory, n: u16, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "UxTheme.dll", &ImportName::Ordinal(n), args, 0)
        .unwrap_or_else(|| panic!("ordinal {n} not handled"))
        .value
}

#[test]
fn the_dark_mode_functions_are_exported_by_ordinal_only() {
    // Windows has them by ordinal and not by name.
    let line = WINDOWS_2022.lines().find(|l| l.starts_with("ordinals:")).unwrap();
    let ordinals: Vec<u16> = line.split_whitespace().skip(1).map(|n| n.parse().unwrap()).collect();
    for (n, args) in [(104, 0), (132, 0), (133, 2), (135, 1), (136, 0), (137, 1), (138, 0), (139, 0)] {
        assert!(ordinals.contains(&n), "{n}");
        assert_eq!(crate::win32::arg_count("UxTheme.dll", &ImportName::Ordinal(n)), Some(args), "{n}");
        assert_eq!(crate::win32::arg_count("uxtheme.dll", &ImportName::Ordinal(n)), Some(args), "{n}");
    }
    for name in ["ShouldAppsUseDarkMode", "AllowDarkModeForWindow", "SetPreferredAppMode", "RefreshImmersiveColorPolicyState", "FlushMenuThemes", "IsDarkModeAllowedForWindow", "ShouldSystemUseDarkMode", "IsDarkModeAllowedForApp"] {
        assert!(WINDOWS_2022.contains(&alloc::format!("by name {name} 0")), "{name}");
        assert_eq!(crate::win32::arg_count("UxTheme.dll", &ImportName::ByName(name.into())), None, "{name}");
    }
    // Another DLL's ordinal 132 is not uxtheme's.
    assert_eq!(ordinal_name("COMCTL32.dll", 132), None);
}

/// SetPreferredAppMode returns the mode before, and keeps any value.
#[test]
fn set_preferred_app_mode_answers_the_mode_before() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(1);
    let mut calls = 0;
    for line in WINDOWS_2022.lines().filter(|l| l.starts_with("SetPreferredAppMode(")) {
        let mode: u32 = line["SetPreferredAppMode(".len()..line.find(')').unwrap()].parse().unwrap();
        let before = u64::from_str_radix(line.rsplit(' ').next().unwrap().trim_start_matches("0x"), 16).unwrap();
        assert_eq!(u64::from(ordinal(&ctx, &mut memory, 135, &[mode])), before, "{line}");
        calls += 1;
    }
    assert_eq!(calls, 10);
}

/// ShouldAppsUseDarkMode follows AppsUseLightTheme unless the program
/// forced a mode; ShouldSystemUseDarkMode follows SystemUsesLightTheme
/// whatever the mode; IsDarkModeAllowedForApp is the mode's.
#[test]
fn should_use_dark_mode_answers_as_windows() {
    let mut rows = 0;
    for line in WINDOWS_2022.lines().filter(|l| l.starts_with("mode ") || l.starts_with("start:") || l.starts_with("restored:")) {
        let mode = if line.starts_with("mode ") { line[5..6].parse().unwrap() } else { 0 };
        let (apps, system) = (field(line, "apps"), field(line, "system"));
        assert_eq!(u32::from(should_apps_use_dark_mode(mode, apps == 0)), al(field(line, "132")), "{line}");
        assert_eq!(u32::from(system == 0), al(field(line, "138")), "{line}");
        assert_eq!(u32::from(dark_mode_allowed_for_app(mode)), al(field(line, "139")), "{line}");
        rows += 1;
    }
    assert_eq!(rows, 18);
    // Server 2025 answers the same once RefreshImmersiveColorPolicyState
    // has read the values again (before it, what it read last).
    for line in WINDOWS_2025.lines().filter(|l| l.starts_with("mode ") && l.contains("refreshed")) {
        let mode = line[5..6].parse().unwrap();
        assert_eq!(u32::from(should_apps_use_dark_mode(mode, field(line, "apps") == 0)), al(field(line, "132")), "{line}");
    }
}

/// Through the ordinals: the forced modes, and OTW's look in use where
/// the user's key has no AppsUseLightTheme.
#[test]
fn should_apps_use_dark_mode_through_the_ordinals() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(1);
    for mode in [theme::Mode::Dark, theme::Mode::Light] {
        theme::set_mode(mode);
        let dark = u32::from(mode == theme::Mode::Dark);
        assert_eq!(ordinal(&ctx, &mut memory, 132, &[]), dark);
        assert_eq!(ordinal(&ctx, &mut memory, 138, &[]), dark);
        assert_eq!(ordinal(&ctx, &mut memory, 139, &[]), 0);
        ordinal(&ctx, &mut memory, 135, &[APP_MODE_FORCE_DARK]);
        assert_eq!((ordinal(&ctx, &mut memory, 132, &[]), ordinal(&ctx, &mut memory, 139, &[])), (1, 1));
        ordinal(&ctx, &mut memory, 135, &[APP_MODE_FORCE_LIGHT]);
        assert_eq!((ordinal(&ctx, &mut memory, 132, &[]), ordinal(&ctx, &mut memory, 139, &[])), (0, 0));
        assert_eq!(ordinal(&ctx, &mut memory, 138, &[]), dark, "the system's: not the program's mode");
        ordinal(&ctx, &mut memory, 135, &[0]);
        // Nothing to answer.
        assert_eq!(ordinal(&ctx, &mut memory, 104, &[]), 0);
        assert_eq!(ordinal(&ctx, &mut memory, 136, &[]), 0);
    }
}

/// AllowDarkModeForWindow answers whether the window was allowed before
/// (any value but 0 allows; no window: FALSE and
/// ERROR_INVALID_WINDOW_HANDLE); IsDarkModeAllowedForWindow is true only
/// while the program allows or forces dark mode, for an allowed window
/// or NULL. Replayed call by call in every app mode.
#[test]
fn allow_dark_mode_for_window_answers_as_windows() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(1);
    let (top, child) = (0x1_0040, 0x1_0042);
    {
        let gui = &mut ctx.shared.borrow_mut().gui;
        gui.windows.push(crate::win32::GuestWindow { hwnd: top, ..Default::default() });
        gui.windows.push(crate::win32::GuestWindow { hwnd: child, parent: top, ..Default::default() });
    }
    let hwnd_of = |what: &str| match what {
        "top" => top,
        "child" => child,
        "null" => 0,
        "desktop" => crate::win32::user::DESKTOP_HWND,
        _ => 0x7_7770,
    };
    let mut rows = 0;
    for block in WINDOWS_2022.split("app mode ").skip(1) {
        let mode: u32 = block[..1].parse().unwrap();
        ordinal(&ctx, &mut memory, 135, &[mode]);
        for line in block.lines().skip(1).take_while(|l| !l.starts_with("set ") && !l.starts_with("app mode")) {
            if line.starts_with(' ') {
                continue;
            }
            let (what, rest) = line.split_once(": ").unwrap();
            let hwnd = hwnd_of(what);
            let want: Vec<u32> = rest.split_whitespace().filter(|f| !f.starts_with("err=")).map(|f| al(field(f, f.split('=').next().unwrap()))).collect();
            let errors: Vec<u32> = rest.split_whitespace().filter(|f| f.starts_with("err=")).map(|f| field(f, "err") as u32).collect();
            let mut got = Vec::new();
            let mut got_errors = Vec::new();
            got.push(ordinal(&ctx, &mut memory, 137, &[hwnd]));
            ctx.shared.borrow_mut().last_error = 0;
            got.push(ordinal(&ctx, &mut memory, 133, &[hwnd, 1]));
            got_errors.push(ctx.shared.borrow().last_error);
            got.push(ordinal(&ctx, &mut memory, 137, &[hwnd]));
            got.push(ordinal(&ctx, &mut memory, 133, &[hwnd, 1]));
            ctx.shared.borrow_mut().last_error = 0;
            got.push(ordinal(&ctx, &mut memory, 133, &[hwnd, 0]));
            got_errors.push(ctx.shared.borrow().last_error);
            got.push(ordinal(&ctx, &mut memory, 137, &[hwnd]));
            got.push(ordinal(&ctx, &mut memory, 133, &[hwnd, 2]));
            got.push(ordinal(&ctx, &mut memory, 137, &[hwnd]));
            got.push(ordinal(&ctx, &mut memory, 133, &[hwnd, 0]));
            got.push(ordinal(&ctx, &mut memory, 137, &[hwnd]));
            assert_eq!(got, want, "mode {mode}: {line}");
            assert_eq!(got_errors, errors, "mode {mode}: {line}");
            rows += 1;
        }
    }
    assert_eq!(rows, 20);
}

/// DwmGetColorizationColor: the colour WM_DWMCOLORIZATIONCOLORCHANGED
/// carries, blended opaquely (#1030).
#[test]
fn dwm_get_colorization_color_is_the_accents() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(1);
    for mode in [theme::Mode::Dark, theme::Mode::Light] {
        theme::set_mode(mode);
        assert_eq!(api(&ctx, &mut memory, "dwmapi.dll", "DwmGetColorizationColor", &[0x100, 0x104]), S_OK);
        assert_eq!(memory.read_u32(0x100), Some(theme::colorization_color()));
        assert_eq!(memory.read_u32(0x104), Some(1));
        let (pid, m) = &theme::change_messages(&[(0x1_0010, 3)])[1];
        assert_eq!((*pid, m.wparam, m.lparam), (3, memory.read_u32(0x100).unwrap(), 1));
    }
    theme::set_mode(theme::Mode::Dark);
}

// ── Windows' parts, sizes, margins and fonts (#488) ─────────────────────

/// Every class Windows' style opens, every part it has and every state
/// that answers differently (scripts/windows-oracle/theme488.c, Server
/// 2022), replayed through the functions: OpenThemeData,
/// IsThemePartDefined, GetThemePartSize (TS_MIN, TS_TRUE, TS_DRAW in a
/// 100x40 rectangle), GetThemeMargins (sizing, content) and GetThemeFont.
#[test]
fn parts_measure_as_windows() {
    let ctx = themed_ctx();
    let mut memory = Sparse::new(4);
    let parts = WINDOWS_2022.split("== dark").next().unwrap();
    let mut theme = 0;
    let mut part = 0;
    let (mut classes, mut rows) = (0, 0);
    gdi::write_rect(&mut memory, 0x300, Rect::new(0, 0, 100, 40));
    for line in parts.lines() {
        if let Some(rest) = line.strip_prefix("class ") {
            let (name, open) = rest.split_once(" open=").unwrap();
            if name.contains("::") {
                theme = 0;
                continue;
            }
            let list = wide(&mut memory, 0x100, name);
            theme = ux(&ctx, &mut memory, "OpenThemeData", &[0, list]);
            assert_eq!(u32::from(theme != 0), open.parse::<u32>().unwrap(), "{line}");
            if theme != 0 {
                assert_eq!(class_of(theme).map(Class::name), Some(name), "{line}");
                classes += 1;
            }
            continue;
        }
        if theme == 0 {
            continue;
        }
        let (state, fields) = if let Some(rest) = line.strip_prefix("part ") {
            let mut words = rest.splitn(4, ' ');
            let _class = words.next();
            part = words.next().unwrap().parse().unwrap();
            let defined = words.next().unwrap();
            let defined: u32 = defined.strip_prefix("def=").unwrap().parse().unwrap();
            assert_eq!(ux(&ctx, &mut memory, "IsThemePartDefined", &[theme, part, 0]), defined, "{line}");
            (1, words.next().unwrap())
        } else if let Some(rest) = line.strip_prefix("  state ") {
            let (state, fields) = rest.split_once(' ').unwrap();
            (state.parse::<u32>().unwrap(), fields)
        } else {
            continue;
        };
        let want = |name: &str| fields.split(' ').find_map(|f| f.strip_prefix(name).and_then(|f| f.strip_prefix('='))).unwrap();
        // GetThemeFont's face has a space in it: the font field is the
        // text between "font=" and " text=".
        let font_want = &fields[fields.find(" font=").unwrap() + 6..fields.find(" text=").unwrap()];
        for (kind, name) in [(0, "min"), (1, "true"), (2, "draw")] {
            let rect = if kind == 2 { 0x300 } else { 0 };
            let hr = ux(&ctx, &mut memory, "GetThemePartSize", &[theme, 0, part, state, rect, kind, 0x200]);
            let got = if hr == S_OK {
                alloc::format!("{}x{}", memory.read_u32(0x200).unwrap() as i32, memory.read_u32(0x204).unwrap() as i32)
            } else {
                alloc::format!("{hr:08X}")
            };
            assert_eq!(got, want(name), "{name}: {line}");
        }
        for (property, name) in [(tmt::SIZINGMARGINS, "sizing"), (tmt::CONTENTMARGINS, "content")] {
            let hr = ux(&ctx, &mut memory, "GetThemeMargins", &[theme, 0, part, state, property, 0x300, 0x200]);
            let got = if hr == S_OK {
                let m: Vec<String> = (0..4).map(|i| (memory.read_u32(0x200 + i * 4).unwrap() as i32).to_string()).collect();
                m.join(",")
            } else {
                "-".into()
            };
            assert_eq!(got, want(name), "{name}: {line}");
        }
        let hr = ux(&ctx, &mut memory, "GetThemeFont", &[theme, 0, part, state, 210, 0x400]);
        let got = if hr == S_OK {
            let face = memory.read_bytes(0x400 + 28, 64).unwrap();
            let face: Vec<u16> = face.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
            let byte = memory.read_bytes(0x400 + 20, 1).unwrap()[0];
            alloc::format!("{}/{}/{}/{}", String::from_utf16_lossy(&face), memory.read_u32(0x400).unwrap() as i32, memory.read_u32(0x410).unwrap(), byte)
        } else {
            "-".into()
        };
        assert_eq!(got, font_want, "font: {line}");
        for (property, name) in [(tmt::TEXTCOLOR, "text"), (tmt::FILLCOLOR, "fill"), (tmt::BORDERCOLOR, "border"), (tmt::GLYPHTEXTCOLOR, "glyph")] {
            memory.write_u32(0x200, 0x12_3456).unwrap();
            let hr = ux(&ctx, &mut memory, "GetThemeColor", &[theme, part, state, property, 0x200]);
            if want(name) == "-" {
                assert_eq!((hr, memory.read_u32(0x200)), (E_PROP_ID_UNSUPPORTED, Some(0x12_3456)), "{name}: {line}");
            } else {
                assert_eq!(hr, S_OK, "{name}: {line}");
            }
        }
        rows += 1;
    }
    assert_eq!(classes, 41);
    assert_eq!(rows, 853);
}

/// The classes Windows' style has not (PAGE, TRAYNOTIFY, COMBOBOXEX, ...)
/// open no theme, as there.
#[test]
fn classes_windows_has_not_open_no_theme() {
    let ctx = themed_ctx();
    let mut memory = Sparse::new(4);
    let closed: Vec<&str> = WINDOWS_2022.lines().filter_map(|l| l.strip_prefix("class ")?.strip_suffix(" open=0")).collect();
    assert!(closed.contains(&"PAGE") && closed.contains(&"COMBOBOXEX"), "{closed:?}");
    for name in closed {
        let list = wide(&mut memory, 0x100, name);
        assert_eq!(ux(&ctx, &mut memory, "OpenThemeData", &[0, list]), 0, "{name}");
    }
    // The table's classes are the style's, in the handles' order.
    for (index, class) in look::CLASSES.iter().enumerate() {
        assert_eq!(class.index() as usize, index);
        assert_eq!(Class::named(class.name()), Some(*class));
    }
}

/// The parts of the classes new to the style look as their roles in
/// Windows' style: headings and links in the accent, panels filled, text
/// parts with nothing to draw but text; menus in OTW's palette.
#[test]
fn new_classes_draw_in_otws_colours() {
    let ctx = themed_ctx();
    let mut memory = Sparse::new(4);
    let colour = |memory: &mut Sparse, class: Class, part: u32, state: u32, property: u32| {
        assert_eq!(ux(&ctx, memory, "GetThemeColor", &[handle(class), part, state, property, 0x200]), S_OK, "{class:?} {part} {state}");
        gfx::colorref_to_rgb(memory.read_u32(0x200).unwrap())
    };
    // TEXT_MAININSTRUCTION, TEXT_BODYTEXT, TEXT_HYPERLINKTEXT (disabled).
    assert_eq!(colour(&mut memory, Class::TextStyle, 1, 1, tmt::TEXTCOLOR), theme::accent_strong());
    assert_eq!(colour(&mut memory, Class::TextStyle, 4, 1, tmt::TEXTCOLOR), look::INK);
    assert_eq!(colour(&mut memory, Class::TextStyle, 6, 4, tmt::TEXTCOLOR), look::INK_DISABLED);
    assert_eq!(colour(&mut memory, Class::Link, 1, 1, tmt::TEXTCOLOR), theme::accent_strong());
    // TDLG_PRIMARYPANEL white, TDLG_SECONDARYPANEL a face.
    assert_eq!(look::look(Class::TaskDialog, 1, 1).unwrap().fill, Some(look::FIELD));
    assert_eq!(look::look(Class::TaskDialog, 9, 1).unwrap().fill, Some(look::FACE_DISABLED));
    assert_eq!(look::look(Class::TaskDialog, 2, 1).unwrap().fill, None, "the main instruction: text only");
    // Menus: a hot item in the light palette's highlight, a disabled
    // one's text dimmed (`menu_tests.rs`, #2654).
    assert_eq!(look::look(Class::Menu, 14, 2).unwrap().fill, Some(theme::LIGHT.menu_hot));
    assert_eq!(look::look(Class::Menu, 14, 1).unwrap().fill, None);
    assert_eq!(look::look(Class::Menu, 14, 3).unwrap().text, theme::LIGHT.text_disabled);
    assert_eq!(look::look(Class::Menu, 9, 1).unwrap().fill, Some(theme::LIGHT.surface));
    // Headings take Windows' fonts: TEXT_MAININSTRUCTION is 16 high,
    // TEXT_BODYTITLE bold.
    let text = handle(Class::TextStyle);
    assert_eq!(ux(&ctx, &mut memory, "GetThemeFont", &[text, 0, 1, 1, 210, 0x400]), S_OK);
    assert_eq!(memory.read_u32(0x400), Some(-16i32 as u32));
    assert_eq!(ux(&ctx, &mut memory, "GetThemeFont", &[text, 0, 3, 1, 210, 0x400]), S_OK);
    assert_eq!(memory.read_u32(0x410), Some(700));
    assert_eq!(ux(&ctx, &mut memory, "GetThemeFont", &[text, 0, 1, 1, 9999, 0x400]), E_PROP_ID_UNSUPPORTED);
    // Drawn into a DC, a panel fills and a text part draws nothing.
    let (dc, bits) = dib_dc(&ctx, &mut memory);
    let fill = api(&ctx, &mut memory, "GDI32.dll", "GetStockObject", &[4]); // BLACK_BRUSH
    gdi::write_rect(&mut memory, 0x300, Rect::new(0, 0, 40, 30));
    api(&ctx, &mut memory, "USER32.dll", "FillRect", &[dc, 0x300, fill]);
    gdi::write_rect(&mut memory, 0x310, Rect::new(0, 0, 20, 30));
    assert_eq!(ux(&ctx, &mut memory, "DrawThemeBackground", &[handle(Class::TaskDialog), dc, 1, 1, 0x310, 0]), S_OK);
    gdi::write_rect(&mut memory, 0x320, Rect::new(20, 0, 40, 30));
    assert_eq!(ux(&ctx, &mut memory, "DrawThemeBackground", &[handle(Class::TaskDialog), dc, 2, 1, 0x320, 0]), S_OK);
    assert_eq!(pixel(&mut memory, bits, 10, 15), look::FIELD);
    assert_eq!(pixel(&mut memory, bits, 30, 15), 0);
}

// ── Buffered painting, theme text options, typed properties (#488) ──────

/// A 200 x 100 top-down 32-bit DIB in a memory DC, as theme488b's target:
/// (dc, bits).
fn probe_target(ctx: &ApiContext, memory: &mut Sparse) -> (u32, u32) {
    let header: Vec<u8> = [40u32, 200, (-100i32) as u32]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .chain([1u16, 32].iter().flat_map(|v| v.to_le_bytes()))
        .chain([0u8; 24])
        .collect();
    memory.write_bytes(0x1000, &header).unwrap();
    let dc = api(ctx, memory, "GDI32.dll", "CreateCompatibleDC", &[0]);
    let section = api(ctx, memory, "GDI32.dll", "CreateDIBSection", &[dc, 0x1000, 0, 0x1100, 0, 0]);
    api(ctx, memory, "GDI32.dll", "SelectObject", &[dc, section]);
    (dc, memory.read_u32(0x1100).unwrap())
}

fn fill_target(memory: &mut Sparse, bits: u32, value: u32) {
    let bytes: Vec<u8> = (0..200 * 100).flat_map(|_| value.to_le_bytes()).collect();
    memory.write_bytes(bits, &bytes).unwrap();
}

fn tpx(memory: &mut Sparse, bits: u32, x: u32, y: u32) -> u32 {
    memory.read_u32(bits + (y * 200 + x) * 4).unwrap()
}

/// C's `%#lx`.
fn hex(value: u32) -> String {
    if value == 0 { "0".into() } else { format!("{value:#x}") }
}

/// theme488b's `begin_case`, the same calls, its lines as it prints them.
fn begin_case(ctx: &ApiContext, memory: &mut Sparse, (dc, bits): (u32, u32), what: &str, format: u32, flags: u32, update: bool, clip: bool) -> Vec<String> {
    const FORMATS: [&str; 4] = ["COMPATIBLEBITMAP", "DIB", "TOPDOWNDIB", "TOPDOWNMONODIB"];
    let gdi32 = |ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]| api(ctx, memory, "GDI32.dll", name, args);
    let mut lines = Vec::new();
    fill_target(memory, bits, 0x0011_2233);
    gdi32(ctx, memory, "SaveDC", &[dc]);
    if clip {
        gdi32(ctx, memory, "IntersectClipRect", &[dc, 0, 0, 50, 50]);
    }
    gdi32(ctx, memory, "SetTextColor", &[dc, 0xFF_0000]);
    gdi32(ctx, memory, "SetBkMode", &[dc, 1]);
    gdi::write_rect(memory, 0x2000, Rect::new(10, 20, 110, 70));
    // BP_PAINTPARAMS { cbSize, dwFlags, prcExclude, pBlendFunction }.
    for (at, value) in [(0x2100, 16), (0x2104, flags), (0x2108, 0), (0x210C, 0)] {
        memory.write_u32(at, value).unwrap();
    }
    memory.write_u32(0x2200, 0).unwrap();
    let h = ux(ctx, memory, "BeginBufferedPaint", &[dc, 0x2000, format, if flags != 0 { 0x2100 } else { 0 }, 0x2200]);
    let mem = memory.read_u32(0x2200).unwrap();
    lines.push(format!("buffered {what} {} flags={} clip={}: handle={} mem={}", FORMATS[format as usize], hex(flags), u8::from(clip), u8::from(h != 0), u8::from(mem != 0)));
    let hr = ux(ctx, memory, "GetBufferedPaintTargetRect", &[h, 0x2300]);
    let tr = gdi::read_rect(memory, 0x2300).unwrap();
    let same = ux(ctx, memory, "GetBufferedPaintDC", &[h]) == mem;
    let target_same = ux(ctx, memory, "GetBufferedPaintTargetDC", &[h]) == dc;
    lines.push(format!("  target rect hr={} {},{},{},{} dc same={} target dc same={}", hex(hr), tr.left, tr.top, tr.right, tr.bottom, u8::from(same), u8::from(target_same)));
    memory.write_u32(0x2400, 0).unwrap();
    memory.write_u32(0x2408, 0).unwrap();
    let hr = ux(ctx, memory, "GetBufferedPaintBits", &[h, 0x2400, 0x2408]);
    let (buffer, row) = (memory.read_u32(0x2400).unwrap(), memory.read_u32(0x2408).unwrap());
    let mut line = format!("  bits hr={} row={row}", hex(hr));
    if hr == 0 && buffer != 0 {
        line += &format!(" first={:08X}", memory.read_u32(buffer).unwrap());
    }
    lines.push(line);
    gdi32(ctx, memory, "GetViewportOrgEx", &[mem, 0x2500]);
    gdi32(ctx, memory, "GetWindowOrgEx", &[mem, 0x2508]);
    let kind = gdi32(ctx, memory, "GetClipBox", &[mem, 0x2510]);
    let n = |memory: &mut Sparse, at: u32| memory.read_u32(at).unwrap() as i32;
    let bitmap = gdi32(ctx, memory, "GetCurrentObject", &[mem, 7]);
    memory.write_bytes(0x2600, &[0; 32]).unwrap();
    gdi32(ctx, memory, "GetObjectW", &[bitmap, 24, 0x2600]);
    let bpp = memory.read_bytes(0x2612, 2).map(|b| u16::from_le_bytes([b[0], b[1]])).unwrap();
    lines.push(format!(
        "  viewport {},{} window {},{} clip {kind} {},{},{},{} bitmap {}x{} bpp={bpp}",
        n(memory, 0x2500),
        n(memory, 0x2504),
        n(memory, 0x2508),
        n(memory, 0x250C),
        n(memory, 0x2510),
        n(memory, 0x2514),
        n(memory, 0x2518),
        n(memory, 0x251C),
        n(memory, 0x2604),
        n(memory, 0x2608)
    ));
    let text = gdi32(ctx, memory, "GetTextColor", &[mem]);
    let font = |ctx: &ApiContext, memory: &mut Sparse, kind: u32| gdi32(ctx, memory, "GetCurrentObject", &[mem, kind]) == gdi32(ctx, memory, "GetCurrentObject", &[dc, kind]);
    let (font_same, brush_same) = (font(ctx, memory, 6), font(ctx, memory, 2));
    let mode = gdi32(ctx, memory, "GetBkMode", &[mem]);
    lines.push(format!("  text color {} (target's {}) bk mode {mode} font same={} brush same={}", hex(text), u8::from(text == 0xFF_0000), u8::from(font_same), u8::from(brush_same)));
    let px: Vec<String> = [(10, 20), (60, 45), (109, 69)].iter().map(|&(x, y)| hex(gdi32(ctx, memory, "GetPixel", &[mem, x, y]))).collect();
    lines.push(format!("  first pixels {}", px.join(" ")));
    let red = gdi32(ctx, memory, "CreateSolidBrush", &[0x0000FF]);
    gdi::write_rect(memory, 0x2700, Rect::new(30, 30, 50, 50));
    api(ctx, memory, "USER32.dll", "FillRect", &[mem, 0x2700, red]);
    gdi32(ctx, memory, "SetPixelV", &[mem, 5, 5, 0x00FF00]);
    gdi32(ctx, memory, "SetPixelV", &[mem, 105, 65, 0x00FF00]);
    gdi32(ctx, memory, "DeleteObject", &[red]);
    lines.push(format!("  before end: target {:08X}", tpx(memory, bits, 35, 35)));
    let hr = ux(ctx, memory, "EndBufferedPaint", &[h, u32::from(update)]);
    let at: Vec<String> = [(35, 35), (5, 5), (105, 65), (100, 60), (150, 90), (80, 40)].iter().map(|&(x, y)| format!("{:08X}", tpx(memory, bits, x, y))).collect();
    lines.push(format!("  end({}) hr={} target: drawn {} outside {} corner {} undrawn {} far {} clipped {}", u8::from(update), hex(hr), at[0], at[1], at[2], at[3], at[4], at[5]));
    gdi32(ctx, memory, "RestoreDC", &[dc, (-1i32) as u32]);
    lines
}

/// #488: buffered painting replayed call by call from Windows
/// (theme488b's "buffered", Server 2022; 2025 the same): the buffer's
/// rectangle, DCs, bits and their row, its window origin and clipping,
/// what it starts as and takes from the target, and what EndBufferedPaint
/// copies: the whole rectangle (undrawn pixels too) within the target's
/// clipping, or nothing; then BufferedPaintClear, BufferedPaintSetAlpha,
/// nested buffers, an empty rectangle, no DC and no handle.
#[test]
fn buffered_painting_replays_windows() {
    const WINDOWS: &str = include_str!("../testdata/theme488b-buffered-windows.txt");
    let ctx = themed_ctx();
    let mut memory = Sparse::new(4);
    let target = probe_target(&ctx, &mut memory);
    let (dc, bits) = target;
    let mut lines = vec![format!("BufferedPaintInit {}", hex(ux(&ctx, &mut memory, "BufferedPaintInit", &[])))];
    for format in 0..4 {
        lines.extend(begin_case(&ctx, &mut memory, target, "plain", format, 0, true, false));
    }
    lines.extend(begin_case(&ctx, &mut memory, target, "no update", 0, 0, false, false));
    lines.extend(begin_case(&ctx, &mut memory, target, "erase", 0, 1, true, false));
    lines.extend(begin_case(&ctx, &mut memory, target, "erase", 2, 1, true, false));
    lines.extend(begin_case(&ctx, &mut memory, target, "clipped", 0, 0, true, true));
    lines.extend(begin_case(&ctx, &mut memory, target, "noclip", 0, 2, true, true));
    // (An exclude rectangle: no difference, as the plain case's lines.)
    // Clear and alpha.
    fill_target(&mut memory, bits, 0x0011_2233);
    gdi::write_rect(&mut memory, 0x2000, Rect::new(10, 20, 110, 70));
    let h = ux(&ctx, &mut memory, "BeginBufferedPaint", &[dc, 0x2000, 2, 0, 0x2200]);
    let mem = memory.read_u32(0x2200).unwrap();
    assert_eq!(ux(&ctx, &mut memory, "GetBufferedPaintBits", &[h, 0x2400, 0x2408]), S_OK);
    let buffer = memory.read_u32(0x2400).unwrap();
    let whiteness = |ctx: &ApiContext, memory: &mut Sparse| api(ctx, memory, "GDI32.dll", "PatBlt", &[mem, 10, 20, 100, 50, 0x00FF_0062]);
    whiteness(&ctx, &mut memory);
    lines.push(format!("whiteness bits {:08X}", memory.read_u32(buffer).unwrap()));
    let hr = ux(&ctx, &mut memory, "BufferedPaintClear", &[h, 0]);
    lines.push(format!("clear hr={} bits {:08X}", hex(hr), memory.read_u32(buffer).unwrap()));
    whiteness(&ctx, &mut memory);
    gdi::write_rect(&mut memory, 0x2300, Rect::new(10, 20, 60, 70));
    let hr = ux(&ctx, &mut memory, "BufferedPaintSetAlpha", &[h, 0x2300, 128]);
    lines.push(format!("setalpha hr={} bits {:08X} {:08X}", hex(hr), memory.read_u32(buffer).unwrap(), memory.read_u32(buffer + 60 * 4).unwrap()));
    ux(&ctx, &mut memory, "EndBufferedPaint", &[h, 1]);
    lines.push(format!("after setalpha target {:08X} {:08X}", tpx(&mut memory, bits, 10, 20), tpx(&mut memory, bits, 70, 20)));
    // Nested, empty, NULL.
    let a = ux(&ctx, &mut memory, "BeginBufferedPaint", &[dc, 0x2000, 0, 0, 0x2200]);
    let m1 = memory.read_u32(0x2200).unwrap();
    let b = ux(&ctx, &mut memory, "BeginBufferedPaint", &[dc, 0x2000, 0, 0, 0x2200]);
    let m2 = memory.read_u32(0x2200).unwrap();
    lines.push(format!("nested: {} {} different={} dcs different={}", u8::from(a != 0), u8::from(b != 0), u8::from(a != b), u8::from(m1 != m2)));
    let (inner, outer) = (ux(&ctx, &mut memory, "EndBufferedPaint", &[b, 1]), ux(&ctx, &mut memory, "EndBufferedPaint", &[a, 1]));
    lines.push(format!("  end inner {} outer {}", hex(inner), hex(outer)));
    gdi::write_rect(&mut memory, 0x2300, Rect::new(10, 10, 10, 10));
    for (what, target, rect) in [("empty rect", dc, 0x2300), ("null dc", 0, 0x2000)] {
        memory.write_u32(0x2200, 1).unwrap();
        ctx.shared.borrow_mut().last_error = 0;
        let e = ux(&ctx, &mut memory, "BeginBufferedPaint", &[target, rect, 0, 0, 0x2200]);
        lines.push(format!("{what}: handle={} mem={:016X} err={}", u8::from(e != 0), memory.read_u32(0x2200).unwrap(), ctx.shared.borrow().last_error));
    }
    lines.push(format!("end null {}", hex(ux(&ctx, &mut memory, "EndBufferedPaint", &[0, 1]))));
    lines.push(format!("BufferedPaintUnInit {}", hex(ux(&ctx, &mut memory, "BufferedPaintUnInit", &[]))));
    assert!(ctx.shared.borrow().ext.get::<super::UxThemeExt>().buffered.is_empty(), "every buffer ended");

    // (The exclude case's eight lines, the plain one's again, left out.)
    let mut expected: Vec<&str> = WINDOWS.lines().skip_while(|l| !l.starts_with("BufferedPaintInit")).collect();
    let exclude = expected.iter().position(|l| l.starts_with("buffered exclude")).unwrap();
    expected.drain(exclude..exclude + 8);
    for (at, (ours, theirs)) in lines.iter().zip(&expected).enumerate() {
        assert_eq!(ours, theirs, "line {at}");
    }
    assert_eq!(lines.len(), expected.len());
}

/// The target's pixels (RGB) after a draw on white, and the box of the
/// ones not white.
fn drawn(memory: &mut Sparse, bits: u32) -> (Vec<u32>, Option<Rect>) {
    let pixels: Vec<u32> = (0..100).flat_map(|y| (0..200).map(move |x| (x, y))).map(|(x, y)| tpx(memory, bits, x, y) & 0xFF_FFFF).collect();
    let mut b: Option<Rect> = None;
    for (i, &p) in pixels.iter().enumerate() {
        if p != 0xFF_FFFF {
            let (x, y) = ((i % 200) as i32, (i / 200) as i32);
            b = Some(b.map_or(Rect::new(x, y, x + 1, y + 1), |r| Rect::new(r.left.min(x), r.top.min(y), r.right.max(x + 1), r.bottom.max(y + 1))));
        }
    }
    (pixels, b)
}

/// #488: DrawThemeTextEx's options as Windows takes them (theme488b's
/// "textex", Server 2022 and 2025), its results replayed: the part's text
/// colour, DTT_TEXTCOLOR's over it; DTT_CALCRECT draws as without it and
/// leaves the rectangle, DT_CALCRECT draws nothing; DTT_BORDERSIZE an
/// outline a pixel round in crBorder; DTT_COLORPROP of a colour the part
/// has not (a push button's fill) the text colour; a TEXTSTYLE part in its
/// own font; DTT_STATEID, DTT_APPLYOVERLAY, DTT_CALLBACK nothing (the
/// callback never called); a wrong dwSize E_FAIL, nothing drawn; no theme
/// E_HANDLE; DrawThemeText's DTT_GRAYED nothing.
#[test]
fn draw_theme_text_ex_takes_its_options_as_windows_does() {
    const WINDOWS: &str = include_str!("../testdata/theme488b-textex-windows.txt");
    let ctx = themed_ctx();
    let mut memory = Sparse::new(4);
    let (dc, bits) = probe_target(&ctx, &mut memory);
    api(&ctx, &mut memory, "GDI32.dll", "SetTextColor", &[dc, 0x00_8000]);
    let text = wide(&mut memory, 0x3000, "Hello OTW");
    let (button, style) = (handle(Class::Button), handle(Class::TextStyle));
    // DT_SINGLELINE | DT_LEFT | DT_TOP
    let single = 0x20;
    // Draw a case as the probe does; its result, rectangle after and what
    // it drew.
    let case = |memory: &mut Sparse, theme: u32, part: u32, state: u32, flags: u32, options: Option<(u32, &[(u32, u32)])>| {
        fill_target(memory, bits, 0x00FF_FFFF);
        gdi::write_rect(memory, 0x2000, Rect::new(10, 10, 190, 90));
        let opts = match options {
            Some((dw_flags, fields)) => {
                memory.write_bytes(0x2100, &[0; 64]).unwrap();
                memory.write_u32(0x2100, 64).unwrap();
                memory.write_u32(0x2104, dw_flags).unwrap();
                for &(offset, value) in fields {
                    memory.write_u32(0x2100 + offset, value).unwrap();
                }
                0x2100
            }
            None => 0,
        };
        let hr = ux(&ctx, memory, "DrawThemeTextEx", &[theme, dc, part, state, text, u32::MAX, flags, 0x2000, opts]);
        let rect = gdi::read_rect(memory, 0x2000).unwrap();
        let (pixels, ink) = drawn(memory, bits);
        (hr, rect, pixels, ink)
    };
    let windows = |name: &str| -> u32 {
        let line = WINDOWS.lines().find(|l| l.starts_with(&format!("textex {name} part="))).unwrap_or_else(|| panic!("{name}"));
        let hr = line.split("hr=").nth(1).unwrap().split_whitespace().next().unwrap();
        assert!(line.contains("rect=10,10,190,90"), "Windows left the rectangle: {line}");
        number(hr) as u32
    };
    let whole = Rect::new(10, 10, 190, 90);
    let (hr, rect, plain, plain_box) = case(&mut memory, button, 1, 1, single, None);
    assert_eq!((hr, rect), (windows("none"), whole));
    let plain_box = plain_box.expect("drawn");
    let ink = look::look(Class::Button, 1, 1).unwrap().text;
    assert!(plain.contains(&ink) && !plain.contains(&0x00_8000), "the part's text colour, not the DC's");
    for (name, dw, fields) in [("zero opts", 0, &[][..]), ("calcrect", 0x200, &[][..]), ("stateid", 0x100, &[(44, 4)][..]), ("applyoverlay", 0x400, &[][..]), ("callback", 0x1000, &[(56, 0x40_0000), (60, 0x1234)][..]), ("colorprop fill", 0x80, &[(40, 3802)][..]), ("glow", 0x800, &[(52, 8)][..])] {
        let (hr, rect, pixels, _) = case(&mut memory, button, 1, 1, single, Some((dw, fields)));
        assert_eq!((hr, rect), (windows(name), whole), "{name}");
        assert!(pixels == plain, "{name}: drawn as without it");
    }
    let (hr, _, pixels, _) = case(&mut memory, button, 1, 4, single, Some((0, &[])));
    assert_eq!(hr, windows("disabled state"));
    assert!(pixels.contains(&look::INK_DISABLED), "the disabled text colour (OTW's)");
    let (hr, _, pixels, _) = case(&mut memory, button, 1, 1, single, Some((1, &[(8, 0x0000FF)])));
    assert_eq!(hr, windows("textcolor"));
    assert!(pixels.contains(&0xFF0000) && !pixels.contains(&ink), "DTT_TEXTCOLOR's red");
    let (hr, rect, _, ink_box) = case(&mut memory, button, 1, 1, single | 0x400, Some((0, &[])));
    assert_eq!((hr, rect, ink_box), (windows("dt_calcrect"), whole, None), "DT_CALCRECT: nothing drawn");
    for (name, dw) in [("border", 0x22), ("border calcrect", 0x222)] {
        let (hr, rect, pixels, ink_box) = case(&mut memory, button, 1, 1, single, Some((dw, &[(32, 2), (12, 0xFF_0000)])));
        assert_eq!((hr, rect), (windows(name), whole));
        assert_eq!(ink_box, Some(plain_box.inflate(1, 1)), "{name}: a pixel round");
        assert!(pixels.contains(&0x0000FF), "in crBorder's blue");
    }
    let (hr, _, _, ink_box) = case(&mut memory, button, 1, 1, single, Some((1, &[(0, 8), (8, 0xFF)])));
    assert_eq!((hr, ink_box), (windows("bad size"), None));
    let (hr, _, _, ink_box) = case(&mut memory, 0, 1, 1, single, Some((0, &[])));
    assert_eq!((hr, ink_box), (windows("null theme"), None));
    // TEXTSTYLE's main instruction: in its own font, the DC's put back.
    let dc_font = api(&ctx, &mut memory, "GDI32.dll", "GetCurrentObject", &[dc, 6]);
    let (hr, _, main, _) = case(&mut memory, style, 1, 0, single, Some((0x80, &[(40, 3803)])));
    assert_eq!(hr, windows("colorprop"));
    assert_eq!(api(&ctx, &mut memory, "GDI32.dll", "GetCurrentObject", &[dc, 6]), dc_font);
    assert_eq!(ux(&ctx, &mut memory, "GetThemeFont", &[style, dc, 1, 0, 210, 0x4000]), S_OK);
    let font = api(&ctx, &mut memory, "GDI32.dll", "CreateFontIndirectW", &[0x4000]);
    let old = api(&ctx, &mut memory, "GDI32.dll", "SelectObject", &[dc, font]);
    fill_target(&mut memory, bits, 0x00FF_FFFF);
    gdi::write_rect(&mut memory, 0x2000, whole);
    api(&ctx, &mut memory, "GDI32.dll", "SetTextColor", &[dc, gfx::rgb_to_colorref(look::look(Class::TextStyle, 1, 0).unwrap().text)]);
    api(&ctx, &mut memory, "GDI32.dll", "SetBkMode", &[dc, 1]);
    api(&ctx, &mut memory, "USER32.dll", "DrawTextW", &[dc, text, u32::MAX, 0x2000, single]);
    api(&ctx, &mut memory, "GDI32.dll", "SelectObject", &[dc, old]);
    assert!(drawn(&mut memory, bits).0 == main, "drawn as DrawText in the part's font and colour");
    // DrawThemeText's DTT_GRAYED.
    fill_target(&mut memory, bits, 0x00FF_FFFF);
    gdi::write_rect(&mut memory, 0x2000, whole);
    assert_eq!(ux(&ctx, &mut memory, "DrawThemeText", &[button, dc, 1, 1, text, u32::MAX, single, 1, 0x2000]), S_OK);
    assert!(drawn(&mut memory, bits).0 == plain, "DTT_GRAYED: as plain");
}

/// #488: GetThemePosition answers the positions Windows' style has
/// (theme488b's props, replayed), and nothing else; the other typed
/// getters have nothing (GetThemeBitmap E_INVALIDARG, as Windows' for a
/// part with no image); every getter is E_HANDLE without a theme;
/// GetThemeSysInt's TMT_MINCOLORDEPTH 15, GetThemeSysString's file names
/// empty; composition is on.
#[test]
fn typed_theme_properties_answer_as_windows_does() {
    const WINDOWS: &str = include_str!("../testdata/theme488b-positions-windows.txt");
    let ctx = themed_ctx();
    let mut memory = Sparse::new(4);
    let mut seen = 0;
    for line in WINDOWS.lines().filter(|l| l.starts_with("position ")) {
        let words: Vec<&str> = line.split_whitespace().collect();
        let class = Class::named(words[1]).unwrap();
        let (part, state, property) = (words[2].parse::<u32>().unwrap(), words[3].parse::<u32>().unwrap(), words[4].parse::<u32>().unwrap());
        let (x, y) = words[5].split_once(',').unwrap();
        assert_eq!(ux(&ctx, &mut memory, "GetThemePosition", &[handle(class), part, state, property, 0x500]), S_OK, "{line}");
        assert_eq!((memory.read_u32(0x500).unwrap() as i32, memory.read_u32(0x504).unwrap() as i32), (x.parse().unwrap(), y.parse().unwrap()), "{line}");
        seen += 1;
    }
    assert_eq!(seen, 72);
    assert_eq!(ux(&ctx, &mut memory, "GetThemePosition", &[handle(Class::Button), 2, 1, 3403, 0x500]), E_PROP_ID_UNSUPPORTED);
    assert_eq!(ux(&ctx, &mut memory, "GetThemePosition", &[handle(Class::Button), 1, 1, 3403, 0]), E_POINTER);
    let button = handle(Class::Button);
    for (name, args) in [
        ("GetThemeString", [button, 1, 1, 201, 0x500, 64, 0]),
        ("GetThemeFilename", [button, 1, 1, 3001, 0x500, 64, 0]),
        ("GetThemeRect", [button, 1, 1, 3601, 0x500, 0, 0]),
        ("GetThemeIntList", [button, 1, 1, 6000, 0x500, 0, 0]),
        ("GetThemeStream", [button, 1, 1, 213, 0x500, 0x508, 0]),
    ] {
        assert_eq!(ux(&ctx, &mut memory, name, &args), E_PROP_ID_UNSUPPORTED, "{name}");
        let mut none = args;
        none[0] = 0;
        assert_eq!(ux(&ctx, &mut memory, name, &none), E_HANDLE, "{name} without a theme");
    }
    assert_eq!(ux(&ctx, &mut memory, "GetThemeBitmap", &[button, 1, 1, 2, 0, 0x500]), E_INVALIDARG);
    assert_eq!(ux(&ctx, &mut memory, "GetThemeBitmap", &[0, 1, 1, 2, 0, 0x500]), E_HANDLE);
    assert_eq!(ux(&ctx, &mut memory, "GetThemePosition", &[0, 1, 1, 3403, 0x500]), E_HANDLE);
    assert_eq!(ux(&ctx, &mut memory, "GetThemeSysInt", &[button, 1301, 0x500]), S_OK);
    assert_eq!(memory.read_u32(0x500), Some(15));
    assert_eq!(ux(&ctx, &mut memory, "GetThemeSysInt", &[button, 1302, 0x500]), E_INVALIDARG);
    memory.write_u32(0x600, 0x41).unwrap();
    assert_eq!(ux(&ctx, &mut memory, "GetThemeSysString", &[button, 1401, 0x600, 32]), S_OK);
    assert_eq!(memory.read_u32(0x600).map(|v| v & 0xFFFF), Some(0), "empty");
    assert_eq!(ux(&ctx, &mut memory, "GetThemeSysString", &[button, 1405, 0x600, 32]), E_INVALIDARG);
    assert_eq!(ux(&ctx, &mut memory, "IsCompositionActive", &[]), 1);
}

// ── Sub-application classes (#1047) ─────────────────────────────────────

/// A `key=value` word of a line, as text.
fn word<'a>(line: &'a str, key: &str) -> &'a str {
    line.split_whitespace().find_map(|w| w.strip_prefix(key).and_then(|w| w.strip_prefix('='))).unwrap_or_else(|| panic!("{key} in {line}"))
}

/// #1047: every sub-application class Windows' style has apart from its
/// base class (theme488b's "subapps", Server 2022, and the ones only
/// Server 2025 has) replayed: OpenThemeData with `App::Class` in the class
/// list, and a window SetWindowTheme gave the application opening the
/// plain class, open the variant; its parts are the ones Windows defines,
/// with Windows' minimum and true sizes and margins in every state.
#[test]
fn sub_application_classes_replay_windows() {
    const WINDOWS: [&str; 2] = [include_str!("../testdata/theme488b-subapps-windows.txt"), include_str!("../testdata/theme488b-subapps-windows2025.txt")];
    let ctx = themed_ctx();
    some_windows(&ctx);
    let mut memory = Sparse::new(4);
    let (mut classes, mut checked) = (0, 0);
    let mut theme = 0;
    let mut part = 0;
    for line in WINDOWS.iter().flat_map(|text| text.lines()) {
        if let Some(rest) = line.strip_prefix("class ") {
            let name = rest.split_whitespace().next().unwrap();
            let (app, class) = name.split_once("::").unwrap();
            theme = { let list = wide(&mut memory, 0x100, &format!("NoSuchClass;{name}")); ux(&ctx, &mut memory, "OpenThemeData", &[0, list]) };
            assert_eq!(theme_of(theme).map(Theme::name), Some(name), "{line}");
            assert_ne!(theme, handle(theme_of(theme).unwrap().class), "not the base class");
            // By SetWindowTheme's sub-application, for the plain class.
            let app_name = wide(&mut memory, 0x200, &app.to_ascii_lowercase());
            assert_eq!(ux(&ctx, &mut memory, "SetWindowTheme", &[0x60, app_name, 0]), S_OK);
            assert_eq!({ let list = wide(&mut memory, 0x100, class); ux(&ctx, &mut memory, "OpenThemeData", &[0x60, list]) }, theme, "{line}: by SetWindowTheme");
            classes += 1;
            continue;
        }
        let (state, rest) = if let Some(rest) = line.strip_prefix("part ") {
            let mut words = rest.split_whitespace();
            words.next();
            part = words.next().unwrap().parse::<u32>().unwrap();
            let defined = word(line, "def") == "1";
            assert_eq!(ux(&ctx, &mut memory, "IsThemePartDefined", &[theme, part, 0]) != 0, defined, "{line}");
            (0, line)
        } else if let Some(rest) = line.strip_prefix("  state ") {
            (rest.split_whitespace().next().unwrap().parse::<u32>().unwrap(), line)
        } else {
            continue;
        };
        for (kind, key) in [(0, "min"), (1, "true")] {
            let (w, h) = word(rest, key).split_once('x').unwrap();
            assert_eq!(ux(&ctx, &mut memory, "GetThemePartSize", &[theme, 0, part, state, 0, kind, 0x300]), S_OK, "{line}");
            assert_eq!((memory.read_u32(0x300).unwrap(), memory.read_u32(0x304).unwrap()), (w.parse().unwrap(), h.parse().unwrap()), "{key}: {line}");
        }
        for (property, key) in [(3601, "sizing"), (3602, "content")] {
            let hr = ux(&ctx, &mut memory, "GetThemeMargins", &[theme, 0, part, state, property, 0, 0x300]);
            let got: Vec<String> = (0..4).map(|i| (memory.read_u32(0x300 + i * 4).unwrap() as i32).to_string()).collect();
            match word(rest, key) {
                "-" => assert_ne!(hr, S_OK, "no {key}: {line}"),
                want => assert_eq!((hr, got.join(",")), (S_OK, want.to_string()), "{key}: {line}"),
            }
        }
        let opened = theme_of(theme).unwrap();
        for (property, key) in [(tmt::TEXTCOLOR, "text"), (tmt::FILLCOLOR, "fill"), (tmt::BORDERCOLOR, "border"), (tmt::GLYPHTEXTCOLOR, "glyph")] {
            if property == tmt::TEXTCOLOR && opened.check_box_in_dark_mode(part as i32) {
                continue;
            }
            memory.write_u32(0x300, 0x12_3456).unwrap();
            let hr = ux(&ctx, &mut memory, "GetThemeColor", &[theme, part, state, property, 0x300]);
            if word(rest, key) == "-" {
                assert_eq!((hr, memory.read_u32(0x300)), (E_PROP_ID_UNSUPPORTED, Some(0x12_3456)), "{key}: {line}");
            } else {
                assert_eq!(hr, S_OK, "{key}: {line}");
            }
        }
        checked += 1;
    }
    assert_eq!(classes, 62);
    assert!(checked > 2000, "{checked}");
}

/// #1047: a dark-mode application's parts are drawn in OTW's dark look
/// where Windows draws them dark: DarkMode_Explorer's push button (light
/// text on a dark face, hotter lighter) against the base class's light
/// one; Explorer's tree has the item part the base tree lacks, in OTW's
/// light item look.
#[test]
fn dark_mode_sub_applications_draw_dark() {
    let ctx = themed_ctx();
    let mut memory = Sparse::new(4);
    let level = |c: u32| ((c & 0xFF) * 299 + (c >> 8 & 0xFF) * 587 + (c >> 16 & 0xFF) * 114) / 1000;
    let colour = |memory: &mut Sparse, theme: u32, part: u32, state: u32, property: u32| {
        assert_eq!(ux(&ctx, memory, "GetThemeColor", &[theme, part, state, property, 0x300]), S_OK);
        memory.read_u32(0x300).unwrap()
    };
    let dark = { let list = wide(&mut memory, 0x100, "DarkMode_Explorer::Button"); ux(&ctx, &mut memory, "OpenThemeData", &[0, list]) };
    let light = handle(Class::Button);
    assert!(level(colour(&mut memory, dark, 1, 1, tmt::TEXTCOLOR)) > 0xC0, "light text");
    // Windows' push button has no TMT_FILLCOLOR (theme2713.c, #2768);
    // DarkMode::Toolbar has a dark one, lighter when hot.
    assert_eq!(ux(&ctx, &mut memory, "GetThemeColor", &[dark, 1, 1, tmt::FILLCOLOR, 0x300]), E_PROP_ID_UNSUPPORTED);
    assert_eq!(ux(&ctx, &mut memory, "GetThemeColor", &[light, 1, 1, tmt::FILLCOLOR, 0x300]), E_PROP_ID_UNSUPPORTED);
    let dark_bar = { let list = wide(&mut memory, 0x100, "DarkMode::Toolbar"); ux(&ctx, &mut memory, "OpenThemeData", &[0, list]) };
    assert!(level(colour(&mut memory, dark_bar, 1, 1, tmt::FILLCOLOR)) < 0x40, "a dark face");
    assert!(level(colour(&mut memory, dark_bar, 1, 2, tmt::FILLCOLOR)) > level(colour(&mut memory, dark_bar, 1, 1, tmt::FILLCOLOR)), "hot: lighter");
    assert!(level(colour(&mut memory, handle(Class::Toolbar), 1, 1, tmt::FILLCOLOR)) > 0xC0, "the base class's: light");
    // Drawn so.
    let (dc, bits) = dib_dc(&ctx, &mut memory);
    gdi::write_rect(&mut memory, 0x400, Rect::new(0, 0, 40, 30));
    assert_eq!(ux(&ctx, &mut memory, "DrawThemeBackground", &[dark, dc, 1, 1, 0x400, 0]), S_OK);
    assert!(level(gfx::rgb_to_colorref(pixel(&mut memory, bits, 20, 15))) < 0x40);
    // Explorer's tree: TVP_TREEITEM, the base tree's none.
    let explorer = { let list = wide(&mut memory, 0x100, "Explorer::TreeView"); ux(&ctx, &mut memory, "OpenThemeData", &[0, list]) };
    assert_eq!(ux(&ctx, &mut memory, "IsThemePartDefined", &[explorer, 1, 0]), 1);
    assert_eq!(ux(&ctx, &mut memory, "IsThemePartDefined", &[handle(Class::TreeView), 1, 0]), 0);
    assert_eq!(colour(&mut memory, explorer, 1, 3, tmt::FILLCOLOR), gfx::rgb_to_colorref(look::ITEM_SELECTED));
    // A sub-application Windows has no variant of (or none for the
    // class): the base class.
    assert_eq!({ let list = wide(&mut memory, 0x100, "Explorer::Button"); ux(&ctx, &mut memory, "OpenThemeData", &[0, list]) }, light);
    assert_eq!({ let list = wide(&mut memory, 0x100, "NoSuchApp::TreeView"); ux(&ctx, &mut memory, "OpenThemeData", &[0, list]) }, handle(Class::TreeView));
}

// ── High contrast (#1051) ───────────────────────────────────────────────

/// Turn high contrast on or off for this test's thread.
fn high_contrast(on: bool) {
    use crate::win32::access;
    access::set(access::current().with_high_contrast(on));
}

/// #1051: with high contrast on, Windows (theme488b's "hc", Server 2022,
/// replayed; 2025 the same but for its newer scheme) has no theme:
/// IsThemeActive and IsAppThemed 0, OpenThemeData no theme and no error,
/// GetWindowTheme none; GetThemeSysColor the scheme's system colours, as
/// GetSysColor; a handle opened before still answers. Off: all back.
/// OTW's own controls draw classic then, in the scheme's colours: a
/// list's or an edit's client edge in its window text colour.
#[test]
fn high_contrast_turns_the_theme_off_as_on_windows() {
    const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/theme488b-hc-windows.txt");
    let ctx = themed_ctx();
    let mut memory = Sparse::new(4);
    let button = wide(&mut memory, 0x100, "BUTTON");
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x50, class: "SysListView32".into(), ex_style: 0x200, ..Default::default() });
    let old = ux(&ctx, &mut memory, "OpenThemeData", &[0x50, button]);
    assert_ne!(old, 0);
    let flag = |line: &str, key: &str| word(line, key).parse::<u32>().unwrap();
    for (state, on) in [("on:", true), ("off:", false)] {
        high_contrast(on);
        let mut lines = WINDOWS.lines().skip_while(|l| !l.starts_with(&format!("{state} IsThemeActive")));
        let first = lines.next().unwrap();
        assert_eq!(ux(&ctx, &mut memory, "IsThemeActive", &[]), flag(first, "IsThemeActive"), "{first}");
        assert_eq!(ux(&ctx, &mut memory, "IsAppThemed", &[]), flag(first, "IsAppThemed"), "{first}");
        let opens = lines.next().unwrap();
        ctx.shared.borrow_mut().last_error = 0;
        let theme = ux(&ctx, &mut memory, "OpenThemeData", &[0x50, button]);
        assert_eq!(u32::from(theme != 0), flag(opens, "OpenThemeData(BUTTON)"), "{opens}");
        assert_eq!(ctx.shared.borrow().last_error, flag(opens, "err"), "{opens}");
        assert_eq!(u32::from(ux(&ctx, &mut memory, "GetWindowTheme", &[0x50]) != 0), flag(opens, "GetWindowTheme(button)"), "{opens}");
        assert_eq!(ctx.shared.borrow().uxtheme.window_themed(0x50), !on);
        for line in lines.take_while(|l| l.starts_with("  sys ")) {
            let index: u32 = line["  sys ".len()..].split(':').next().unwrap().parse().unwrap();
            let mut words = line.split_whitespace().skip_while(|w| *w != "GetSysColor");
            let windows = number(&format!("0x{}", words.nth(1).unwrap())) as u32;
            // (COLORREF as printed, 0x00BBGGRR. High contrast's scheme is
            // Windows' own; the light colours are OTW's.)
            let sys = gfx::rgb_to_colorref(crate::win32::gdi::sys_color(index));
            if on {
                assert_eq!(sys, windows, "{line}");
            }
            assert_eq!(ux(&ctx, &mut memory, "GetThemeSysColor", &[0, index]), sys, "{line}: the theme's");
            assert_eq!(ux(&ctx, &mut memory, "GetThemeSysColor", &[old, index]), sys, "{line}: the old handle's");
        }
        assert_eq!(ux(&ctx, &mut memory, "GetThemeColor", &[old, 1, 1, tmt::TEXTCOLOR, 0x300]), S_OK, "the old handle answers");
        assert_eq!(memory.read_u32(0x300).unwrap() & 0xFF_FFFF, gfx::rgb_to_colorref(look::INK));
        let edge = crate::win32::user::client_edge_colours(&ctx.shared.borrow(), 0x50);
        if on {
            assert_eq!(edge, (crate::win32::gdi::sys_color(8), crate::win32::gdi::sys_color(5)), "classic, in the scheme's colours");
        } else {
            assert_ne!(edge.0, crate::win32::gdi::sys_color(8), "the theme's field border again");
        }
    }
}

/// theme1082 (#1082), Windows Server 2022 and 2025, the same with
/// comctl32 6 in the manifest or not, console or GUI program: IsAppThemed
/// says whether the theme is loaded in the process. Each of the probe's
/// steps replayed in a fresh process (as the probe ran each in one), with
/// comctl32 6 and without, and the IsAppThemed answers compared line by
/// line (those asked inside WM_NCCREATE and WM_CREATE too).
#[test]
fn is_app_themed_says_whether_the_theme_is_loaded_as_on_windows() {
    const WINDOWS: &str = include_str!("../testdata/theme1082-windows.txt");
    // The four builds (with and without comctl32 6, console and GUI)
    // answered the same.
    let builds: Vec<&str> = WINDOWS.split("\n== ").skip(1).map(|b| b.split_once('\n').unwrap().1.trim_end()).collect();
    assert_eq!(builds.len(), 4);
    assert!(builds.iter().all(|b| *b == builds[0]));
    // Each mode's lines, and the IsAppThemed answers in them.
    let mut modes: Vec<(&str, Vec<u32>)> = Vec::new();
    for line in builds[0].lines() {
        if !line.starts_with(' ') && line.ends_with(':') {
            modes.push((line.trim_end_matches(':'), Vec::new()));
            continue;
        }
        let answers = &mut modes.last_mut().unwrap().1;
        let mut rest = line;
        while let Some(at) = rest.find("IsAppThemed ") {
            rest = &rest[at + "IsAppThemed ".len()..];
            answers.extend(rest.chars().next().and_then(|c| c.to_digit(10)));
        }
        if line.contains("IsAppThemed first asked") {
            answers.extend(line.trim().chars().last().and_then(|c| c.to_digit(10)));
        }
    }
    assert_eq!(modes.len(), 23);
    for (mode, expected) in &modes {
        let (mode, expected) = (*mode, expected.clone());
        for comctl6 in [false, true] {
            // (The STATIC control's procedure is OTW's own.)
            const STATIC_PROC: u32 = 0x7F00_0100;
            let ctx = ApiContext {
                procs: std::rc::Rc::new([(STATIC_PROC, "OTW_StaticProc".to_string())].into_iter().collect()),
                builtin: std::rc::Rc::new([("OTW_StaticProc".to_string(), STATIC_PROC)].into_iter().collect()),
                ..ApiContext::default()
            };
            crate::win32::user::ensure_builtin_classes(&ctx);
            ctx.shared.borrow_mut().uxtheme.themed = comctl6;
            let mut probe = Probe { ctx: &ctx, memory: Sparse::new(4), asked: Vec::new(), log_create: false };
            probe.run(mode);
            assert_eq!(probe.asked, expected, "{mode} (comctl32 6: {comctl6})");
        }
    }
}

/// theme1082.c's program: its window procedure asks IsAppThemed in
/// WM_NCCREATE and WM_CREATE in its "create" mode and hands every message
/// to DefWindowProc.
struct Probe<'a> {
    ctx: &'a ApiContext,
    memory: Sparse,
    /// IsAppThemed's answers, in the order the probe printed them.
    asked: Vec<u32>,
    /// The probe's `log_create`.
    log_create: bool,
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
    fn has_host(&self) -> bool {
        true
    }
    fn pump(&mut self, _block: bool) {}
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        assert_eq!(func, Probe::PROC);
        if self.log_create && (args[1] == crate::win32::user::WM_NCCREATE || args[1] == crate::win32::user::WM_CREATE) {
            self.ask();
        }
        Some(self.call("USER32.dll", "DefWindowProcW", &args[..4]))
    }
}

impl Probe<'_> {
    const PROC: u32 = 0x40_1000;
    // (Strings above 0xFFFF: a class name below is an atom.)
    const CLASS: u32 = 0x2_0000;
    const STATIC: u32 = 0x2_0100;
    const WNDCLASS: u32 = 0x2_0200;
    const BUFFER: u32 = 0x2_0300;
    const BUTTON: u32 = 0x2_0400;

    fn call(&mut self, dll: &str, name: &str, args: &[u32]) -> u32 {
        let ctx = self.ctx;
        crate::win32::dispatch_with_memory(ctx, self, dll, &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name} not handled")).value
    }

    fn ask(&mut self) {
        let themed = self.call("UxTheme.dll", "IsAppThemed", &[]);
        self.asked.push(themed);
    }

    fn register(&mut self) {
        wide(&mut self.memory, Probe::CLASS, "theme1082");
        // WNDCLASSW: lpfnWndProc, ..., lpszClassName.
        for (index, value) in [0, Probe::PROC, 0, 0, 0x40_0000, 0, 0, 0, 0, Probe::CLASS].into_iter().enumerate() {
            self.memory.write_u32(Probe::WNDCLASS + 4 * index as u32, value).unwrap();
        }
        assert_ne!(self.call("USER32.dll", "RegisterClassW", &[Probe::WNDCLASS]), 0);
    }

    fn window(&mut self, class: u32, style: u32, parent: u32) -> u32 {
        let hwnd = self.call("USER32.dll", "CreateWindowExW", &[0, class, 0, style, 50, 50, 300, 200, parent, 0, 0x40_0000, 0]);
        assert_ne!(hwnd, 0, "class {class:#x} style {style:#x} parent {parent:#x}: error {}", self.ctx.shared.borrow().last_error);
        hwnd
    }

    fn top(&mut self, style: u32) -> u32 {
        self.window(Probe::CLASS, style, 0)
    }

    fn destroy(&mut self, hwnd: u32) {
        self.call("USER32.dll", "DestroyWindow", &[hwnd]);
    }

    fn props(&mut self, flags: u32) {
        self.call("UxTheme.dll", "SetThemeAppProperties", &[flags]);
    }

    /// The probe's `mode`, its "at start" first where it asks one.
    fn run(&mut self, mode: &str) {
        const OVERLAPPED: u32 = 0x00CF_0000;
        const VISIBLE: u32 = 0x1000_0000;
        const POPUP: u32 = 0x8000_0000;
        if !["times", "spin", "late", "uxonly", "getprops"].contains(&mode) {
            self.ask();
        }
        match mode {
            // Time loads nothing.
            "none" | "times" | "spin" | "late" => self.ask(),
            "peek" => {
                self.call("USER32.dll", "PeekMessageW", &[Probe::BUFFER, 0, 0, 0, 0]);
                self.ask();
            }
            "getdc" => {
                let dc = self.call("USER32.dll", "GetDC", &[0]);
                self.ask();
                self.call("USER32.dll", "ReleaseDC", &[0, dc]);
            }
            "register" => {
                self.register();
                self.ask();
            }
            "opentheme" => {
                wide(&mut self.memory, Probe::BUTTON, "Button");
                assert_ne!(self.call("UxTheme.dll", "OpenThemeData", &[0, Probe::BUTTON]), 0);
                self.ask();
            }
            "msgonly" => {
                self.register();
                let hwnd = self.window(Probe::CLASS, 0, crate::win32::user::HWND_MESSAGE);
                self.ask();
                self.ask();
                self.destroy(hwnd);
                self.ask();
            }
            "hidden" => {
                self.register();
                let hwnd = self.top(OVERLAPPED);
                self.ask();
                self.ask();
                self.call("USER32.dll", "ShowWindow", &[hwnd, 5]);
                self.ask();
                self.ask();
                self.destroy(hwnd);
                self.ask();
            }
            "popup" => {
                self.register();
                let hwnd = self.top(POPUP);
                self.ask();
                self.destroy(hwnd);
                self.ask();
            }
            "static" => {
                wide(&mut self.memory, Probe::STATIC, "STATIC");
                self.window(Probe::STATIC, POPUP, 0);
                self.ask();
            }
            // (The other thread's window: the theme is the process's.)
            "thread" => {
                self.register();
                let hwnd = self.top(OVERLAPPED);
                self.ask();
                self.destroy(hwnd);
                self.ask();
            }
            "props0" => {
                self.props(0);
                self.ask();
                self.register();
                self.top(OVERLAPPED | VISIBLE);
                self.ask();
                for flags in [3, 1, 2] {
                    self.props(flags);
                    self.ask();
                }
            }
            "props0after" => {
                self.register();
                self.top(OVERLAPPED | VISIBLE);
                self.ask();
                self.props(0);
                self.ask();
                self.props(7);
                self.ask();
            }
            "create" => {
                self.register();
                self.log_create = true;
                self.top(OVERLAPPED);
                self.log_create = false;
                self.ask();
            }
            "uxonly" => {
                self.ask();
                assert_eq!(self.call("UxTheme.dll", "IsThemeActive", &[]), 1);
                self.ask();
                assert_eq!(self.call("UxTheme.dll", "GetThemeAppProperties", &[]), 3);
                self.ask();
            }
            "active" | "activethread" => {
                assert_eq!(self.call("UxTheme.dll", "IsThemeActive", &[]), 1);
                self.ask();
            }
            "getprops" => {
                assert_eq!(self.call("UxTheme.dll", "GetThemeAppProperties", &[]), 3);
                self.ask();
            }
            "setprops" => {
                self.props(3);
                self.ask();
            }
            "composition" => {
                self.call("dwmapi.dll", "DwmIsCompositionEnabled", &[Probe::BUFFER]);
                self.ask();
                assert_eq!(self.call("UxTheme.dll", "IsCompositionActive", &[]), 1);
                self.ask();
            }
            // (LoadLibrary is the loader's, not a call here: comctl32
            // loaded is no theme loaded.)
            "loadlib" => self.ask(),
            other => panic!("mode {other} not replayed"),
        }
    }
}

/// riched2951.c (#3112, Windows Server 2022 and 2025, x86 and x64, with
/// and without comctl32 6): GetThemeBackgroundContentRect on EDIT
/// EP_EDITTEXT (states 1 and 4) insets by TMT_BORDERSIZE (1) on all four
/// sides because TMT_BGTYPE is BT_BORDERFILL and TMT_CONTENTMARGINS is
/// absent (leaving inverted rectangles unclamped), and
/// GetThemeBackgroundExtent expands by the same pixel. Parts with
/// TMT_CONTENTMARGINS 0,0,0,0 (EP_EDITBORDER_NOSCROLL) or BT_IMAGEFILE
/// without content margins (EP_BACKGROUND, BP_GROUPBOX) do not inset.
#[test]
fn edit_content_rect_insets_by_borderfill_border_size() {
    for comctl6 in [false, true] {
        for (ctx, mut m) in [crate::win32::nt6::testing::x86(), crate::win32::nt6::testing::x64()] {
            ctx.shared.borrow_mut().uxtheme.themed = comctl6;
            some_windows(&ctx);
            let name = 0x1000u32;
            let units: Vec<u16> = "EDIT".encode_utf16().collect();
            unicode::write_wide_at(&mut m, u64::from(name), &units, true);
            let call64 = |m: &mut Sparse, fn_name: &str, args: &[u64]| -> u32 {
                let low: Vec<u32> = args.iter().map(|&a| a as u32).collect();
                crate::win32::x64::as_call(&ctx, args, || ux(&ctx, m, fn_name, &low))
            };
            let edit = call64(&mut m, "OpenThemeData", &[0x50, u64::from(name)]);
            assert_eq!(edit, handle(Class::Edit));
            let (in_va, out_va, ext_va) = (0x1100u64, 0x1200u64, 0x1300u64);
            for state in [1u64, 4] {
                // TMT_CONTENTMARGINS itself remains absent on EP_EDITTEXT.
                assert_eq!(
                    call64(&mut m, "GetThemeMargins", &[u64::from(edit), 0, 1, state, u64::from(tmt::CONTENTMARGINS), 0, out_va]),
                    E_PROP_ID_UNSUPPORTED,
                );
                for (input, expected) in [
                    (Rect::new(0, 0, 100, 40), Rect::new(1, 1, 99, 39)),
                    (Rect::new(5, 25, 15, 25), Rect::new(6, 26, 14, 24)),
                    (Rect::new(5, 25, 5, 25), Rect::new(6, 26, 4, 24)),
                ] {
                    gdi::write_rect_at(&mut m, in_va, input).unwrap();
                    assert_eq!(call64(&mut m, "GetThemeBackgroundContentRect", &[u64::from(edit), 0, 1, state, in_va, out_va]), S_OK);
                    assert_eq!(gdi::read_rect_at(&mut m, out_va), Some(expected), "comctl6={comctl6} ptr={} state={state} in={input:?}", m.ptr_size());
                    assert_eq!(call64(&mut m, "GetThemeBackgroundExtent", &[u64::from(edit), 0, 1, state, out_va, ext_va]), S_OK);
                    assert_eq!(gdi::read_rect_at(&mut m, ext_va), Some(input), "extent inverse comctl6={comctl6} state={state} in={input:?}");
                }
                gdi::write_rect_at(&mut m, in_va, Rect::new(0, 0, 100, 40)).unwrap();
                assert_eq!(call64(&mut m, "GetThemeBackgroundExtent", &[u64::from(edit), 0, 1, state, in_va, ext_va]), S_OK);
                assert_eq!(gdi::read_rect_at(&mut m, ext_va), Some(Rect::new(-1, -1, 101, 41)));
            }
            // EP_BACKGROUND (3, BT_IMAGEFILE, no content margins),
            // EP_EDITBORDER_NOSCROLL (6, TMT_CONTENTMARGINS = 0,0,0,0) and
            // BUTTON BP_GROUPBOX (4, BT_IMAGEFILE, no content margins) stay unchanged.
            let whole = Rect::new(0, 0, 100, 40);
            gdi::write_rect_at(&mut m, in_va, whole).unwrap();
            for (th, part) in [(edit, 3u64), (edit, 6), (handle(Class::Button), 4)] {
                assert_eq!(call64(&mut m, "GetThemeBackgroundContentRect", &[u64::from(th), 0, part, 1, in_va, out_va]), S_OK);
                assert_eq!(gdi::read_rect_at(&mut m, out_va), Some(whole), "theme={th:#x} part={part}");
            }
        }
    }
}

/// Across every class, sub-application variant, part and state measured in
/// theme488 and theme488b, GetThemeBackgroundContentRect and
/// GetThemeBackgroundExtent follow TMT_CONTENTMARGINS where defined and
/// TMT_BORDERSIZE where TMT_BGTYPE is BT_BORDERFILL (#3112).
#[test]
fn content_and_extent_rects_follow_borderfill_across_windows_tables() {
    const SUBAPPS: [&str; 2] = [include_str!("../testdata/theme488b-subapps-windows.txt"), include_str!("../testdata/theme488b-subapps-windows2025.txt")];
    let ctx = themed_ctx();
    let mut memory = Sparse::new(4);
    let bounds = Rect::new(0, 0, 100, 40);
    gdi::write_rect(&mut memory, 0x300, bounds);
    let mut check_table = |text: &str, subapps: bool| {
        let mut theme = 0u32;
        let mut part = 0u32;
        let mut rows = 0usize;
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("class ") {
                let name = rest.split_whitespace().next().unwrap();
                let keep = if subapps { rest.contains("differs") } else { !name.contains("::") && rest.ends_with("open=1") };
                theme = if keep {
                    let list = wide(&mut memory, 0x100, name);
                    ux(&ctx, &mut memory, "OpenThemeData", &[0, list])
                } else {
                    0
                };
                continue;
            }
            if theme == 0 {
                continue;
            }
            let state = if let Some(rest) = line.strip_prefix("part ") {
                part = rest.split_whitespace().nth(1).unwrap().parse().unwrap();
                1u32
            } else if let Some(rest) = line.strip_prefix("  state ") {
                rest.split_whitespace().next().unwrap().parse().unwrap()
            } else {
                continue;
            };
            let (l, r, t, b) = match word(line, "content") {
                "-" => {
                    let bsize: i32 = word(line, "bsize").parse().unwrap();
                    let bg: i32 = word(line, "bg").parse().unwrap();
                    let inset = if bg == 1 && bsize > 0 { bsize } else { 0 };
                    (inset, inset, inset, inset)
                }
                margins => {
                    let mut nums = margins.split(',').map(|n| n.parse::<i32>().unwrap());
                    (nums.next().unwrap(), nums.next().unwrap(), nums.next().unwrap(), nums.next().unwrap())
                }
            };
            let want_content = Rect::new(l, t, 100 - r, 40 - b);
            let want_extent = Rect::new(-l, -t, 100 + r, 40 + b);
            assert_eq!(ux(&ctx, &mut memory, "GetThemeBackgroundContentRect", &[theme, 0, part, state, 0x300, 0x400]), S_OK, "{line}");
            assert_eq!(gdi::read_rect(&mut memory, 0x400), Some(want_content), "content: {line}");
            assert_eq!(ux(&ctx, &mut memory, "GetThemeBackgroundExtent", &[theme, 0, part, state, 0x300, 0x500]), S_OK, "{line}");
            assert_eq!(gdi::read_rect(&mut memory, 0x500), Some(want_extent), "extent: {line}");
            rows += 1;
        }
        rows
    };
    assert_eq!(check_table(WINDOWS_2022.split("== dark").next().unwrap(), false), 853);
    assert!(check_table(&SUBAPPS.join("\n"), true) > 2000);
}
