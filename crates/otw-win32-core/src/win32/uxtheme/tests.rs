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

#[test]
fn only_programs_using_comctl32_6_are_themed() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let button = wide(&mut memory, 0x100, "BUTTON");
    assert_eq!(ux(&ctx, &mut memory, "IsAppThemed", &[]), 0);
    assert_eq!(ux(&ctx, &mut memory, "IsThemeActive", &[]), 0);
    assert_eq!(ux(&ctx, &mut memory, "GetThemeAppProperties", &[]), 0);
    assert_eq!(ux(&ctx, &mut memory, "OpenThemeData", &[0, button]), 0, "no theme: the classic look");
    assert_eq!(ux(&ctx, &mut memory, "GetCurrentThemeName", &[0x200, 260, 0, 0, 0, 0]), E_PROP_ID_UNSUPPORTED);

    let ctx = themed_ctx();
    assert_eq!(ux(&ctx, &mut memory, "IsAppThemed", &[]), 1);
    assert_eq!(ux(&ctx, &mut memory, "IsThemeActive", &[]), 1);
    // What WinForms' VisualStyleRenderer.IsSupported asks.
    assert_eq!(ux(&ctx, &mut memory, "GetThemeAppProperties", &[]), 7);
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
        ctx.shared.borrow_mut().uxtheme.sent.clear();
        let got = ux(&ctx, &mut memory, "SetWindowTheme", &[hwnd, app, ids]);
        assert_eq!(got, number(hr) as u32, "{line}");
        let sent: Vec<(u32, u32, u32, u32)> = core::mem::take(&mut ctx.shared.borrow_mut().uxtheme.sent);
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
                let want = value(parts_key) as u32;
                // (Sub-application variants: #1047.)
                if [0x4, 0xFDE].contains(&want) {
                    assert_eq!(parts(&ctx, &mut memory, theme), want, "{line}: {after}");
                }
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
fn module_with_manifest(memory: &mut dyn GuestMemory, base: u32, id: u32, manifest: &str) {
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
        assert_eq!(ux(&ctx, &mut memory, "IsAppThemed", &[]), 0);
        let handle = api(&ctx, &mut memory, "KERNEL32.dll", "CreateActCtxW", &[actctx]);
        assert_eq!(handle, ACTIVATION_CONTEXT, "x64 {x64}");
        assert_eq!(ux(&ctx, &mut memory, "IsAppThemed", &[]), 1, "x64 {x64}");
    }
    // Another manifest: no context, and no theme.
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    module_with_manifest(&mut memory, 0x40_0000, 2, "<assembly><trustInfo/></assembly>");
    memory.write_u32(0x100, 32).unwrap();
    memory.write_u32(0x104, 0x88).unwrap();
    memory.write_u32(0x100 + 20, 2).unwrap();
    memory.write_u32(0x100 + 28, 0x40_0000).unwrap();
    assert_eq!(api(&ctx, &mut memory, "KERNEL32.dll", "CreateActCtxW", &[0x100]), u32::MAX);
    assert_eq!(ux(&ctx, &mut memory, "IsAppThemed", &[]), 0);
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
    for (file, themed) in [("C:\\other.manifest", false), ("C:\\missing.manifest", false), ("C:\\app.manifest", true)] {
        memory.write_bytes(0x200, file.as_bytes()).unwrap();
        memory.write_bytes(0x200 + file.len() as u32, &[0]).unwrap();
        memory.write_u32(0x100, 32).unwrap();
        memory.write_u32(0x104, 0).unwrap();
        memory.write_u32(0x108, 0x200).unwrap();
        let handle = api(&ctx, &mut memory, "KERNEL32.dll", "CreateActCtxA", &[0x100]);
        assert_eq!(handle, if themed { ACTIVATION_CONTEXT } else { u32::MAX }, "{file}");
        assert_eq!(ux(&ctx, &mut memory, "IsAppThemed", &[]), u32::from(themed), "{file}");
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
    assert_eq!(ux(&ctx, &mut memory, "GetThemeColor", &[button, 1, 2, tmt::BORDERCOLOR, 0x200]), S_OK);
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
    assert!(colours.iter().any(|&c| c == theme::text()), "the tooltip's text colour");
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
const WINDOWS_2022: &str = include_str!("../testdata/theme488-windows.txt");
const WINDOWS_2025: &str = include_str!("../testdata/theme488-windows2025.txt");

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
    // Menus: a hot item in the palette's highlight, a disabled one's
    // text dimmed.
    assert_eq!(look::look(Class::Menu, 14, 2).unwrap().fill, Some(theme::menu_hot()));
    assert_eq!(look::look(Class::Menu, 14, 1).unwrap().fill, None);
    assert_eq!(look::look(Class::Menu, 14, 3).unwrap().text, theme::text_disabled());
    assert_eq!(look::look(Class::Menu, 9, 1).unwrap().fill, Some(theme::surface()));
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
