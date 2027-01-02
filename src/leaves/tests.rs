//! The core's questions that the leaves answer (#405): what the core's
//! own unit tests asked while it and the leaves were one crate, and
//! cannot now (a crate's tests see only that crate; these need the leaves
//! registered, which only this crate can do).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::win32::dlls::registry::*;
use crate::win32::nt6::testing::Sparse;
use crate::win32::emf::{self, Record};
use crate::win32::{ApiContext, GuestMemory};

// The registry's own (`win32::dlls::registry`).

#[test]
fn the_leaves_are_asked_in_their_order() {
    let names: Vec<&str> = dlls().iter().map(|dll| dll.name()).collect();
    assert_eq!(names, ["crt", "dwrite", "usp10", "icu", "gdiplus", "wic", "audio", "opengl", "console", "d3d11", "msi", "net", "crypto", "comctl", "shell", "com", "oleaut", "propsys", "xmllite", "dinput8", "d2d1", "dialogs", "controls"]);
    assert!(named("gdiplus").is_some());
    assert!(named("user32").is_none(), "the core is not a leaf");
}

#[test]
fn no_two_leaves_claim_the_same_call() {
    // The order among the leaves changes nothing only while each
    // serves calls no other one does: at each place a chain asks,
    // one leaf at most claims a call.
    let mut entries = Vec::new();
    entry_points(&mut entries);
    assert!(!entries.is_empty());
    let mut calls: Vec<(String, String)> = entries;
    for (dll, name) in [
        ("DWrite.dll", "DWriteCreateFactory"),
        ("USP10.dll", "ScriptStringAnalyse"),
        ("USP10.dll", "ScriptItemize"),
        ("gdiplus.dll", "GdipCreatePen1"),
        ("WindowsCodecs.dll", "WICCreateImagingFactory_Proxy"),
        ("WindowsCodecs.dll", "IWICBitmapSource_CopyPixels_Proxy"),
        ("opengl32.dll", "glBegin"),
        ("glu32.dll", "gluOrtho2D"),
        ("gdi32.dll", "SwapBuffers"),
        ("d3d11.dll", "D3D11CreateDevice"),
        ("dxgi.dll", "CreateDXGIFactory1"),
        ("dcomp.dll", "DCompositionCreateDevice"),
        ("d3dcompiler_47.dll", "D3DCompile"),
        ("winmm.dll", "waveOutOpen"),
        ("dsound.dll", "DirectSoundCreate8"),
        ("avrt.dll", "AvSetMmThreadCharacteristicsW"),
        ("msi.dll", "MsiCreateRecord"),
        ("cabinet.dll", "FDICreate"),
        ("msdelta.dll", "GetDeltaInfoB"),
        ("advpack.dll", "RegInstall"),
        ("KERNEL32.dll", "OTW_MsiExec"),
        ("wsock32.dll", "socket"),
        ("ws2_32.dll", "WSAStartup"),
        ("wininet.dll", "InternetOpenW"),
        ("winhttp.dll", "WinHttpGetIEProxyConfigForCurrentUser"),
        ("iphlpapi.dll", "GetAdaptersAddresses"),
        ("urlmon.dll", "CoInternetSetFeatureEnabled"),
        ("ADVAPI32.dll", "CryptAcquireContextA"),
        ("bcrypt.dll", "BCryptDestroyHash"),
        ("wintrust.dll", "WinVerifyTrust"),
        ("crypt32.dll", "CertOpenStore"),
        ("COMCTL32.dll", "ImageList_Create"),
        ("comctl32.dll", "PropertySheetA"),
        ("ole32.dll", "ShellLinkW_GetPath"),
        ("comdlg32.dll", "ChooseColorA"),
        ("SHELL32.dll", "SHCreateItemFromParsingName"),
        ("ole32.dll", "CreateStreamOnHGlobal"),
        ("ole32.dll", "CreateBindCtx"),
        ("oleaut32.dll", "OleLoadPicturePath"),
        ("oleaut32.dll", "OleCreatePictureIndirect"),
        ("ole32.dll", "PictureDisp_Invoke"),
        ("PROPSYS.dll", "PropVariantToString"),
        ("KERNEL32.dll", "OTW_Notepad"),
        ("KERNEL32.dll", "OTW_Calc"),
        ("comdlg32.dll", "GetOpenFileNameA"),
        ("comdlg32.dll", "GetOpenFileNameW"),
        ("comdlg32.dll", "ChooseFontW"),
        ("comdlg32.dll", "PrintDlgA"),
        ("comdlg32.dll", "FindTextA"),
        ("UxTheme.dll", "OpenThemeData"),
        ("UxTheme.dll", "SetWindowTheme"),
        ("USER32.dll", "CreateMenu"),
        ("USER32.dll", "DialogBoxParamA"),
        ("USER32.dll", "IsDialogMessageA"),
    ] {
        calls.push((dll.to_owned(), name.to_owned()));
    }
    for (dll, name) in &calls {
        let import = ImportName::ByName(name.clone());
        let lower = dll.to_ascii_lowercase();
        let claim = |ask: &dyn Fn(&dyn Dll) -> bool| dlls().iter().filter(|leaf| ask(**leaf)).count();
        let places = [
            claim(&|leaf| leaf.wide32_arg_count(dll, &import).is_some()),
            claim(&|leaf| leaf.arg_count32(dll, name).is_some()),
            claim(&|leaf| leaf.arg_count64(dll, &import).is_some()),
            claim(&|leaf| leaf.late32_arg_count(dll, &import).is_some()),
            claim(&|leaf| leaf.named32_arg_count(dll, name).is_some()),
            claim(&|leaf| leaf.fallback32_arg_count(dll, name).is_some()),
            claim(&|leaf| leaf.ole_arg_count(&lower, name).is_some()),
            claim(&|leaf| leaf.nt6_arg_count(name).is_some()),
            claim(&|leaf| dll.eq_ignore_ascii_case("kernel32.dll") && leaf.apps_arg_count(name).is_some()),
            claim(&|leaf| dll.eq_ignore_ascii_case("comdlg32.dll") && leaf.comdlg_arg_count(name).is_some()),
            claim(&|leaf| leaf.xp_dialog_arg_count(name).is_some()),
            claim(&|leaf| dll.eq_ignore_ascii_case("uxtheme.dll") && leaf.uxtheme_arg_count(name).is_some()),
            claim(&|leaf| dll.eq_ignore_ascii_case("user32.dll") && leaf.user_arg_count(name).is_some()),
        ];
        assert!(places.iter().all(|&leaves| leaves <= 1), "{dll}!{name}: {places:?}");
        assert!(places.iter().any(|&leaves| leaves == 1), "{dll}!{name}: no leaf serves it");
        // A 32-bit program's call goes to one place (apart from NT 6's
        // fallback and COMDLG32's W dialogs at xp_user).
        let for_32_bit = places[0] + places[1] + places[3] + places[4] + places[5] + places[6] + places[7] + places[8] + places[9] + places[10] + places[11] + places[12];
        let shared_32 = (places[7] == 1 || (places[9] == 1 && places[10] == 1)) && for_32_bit == 2;
        assert!(for_32_bit <= 1 || shared_32, "{dll}!{name}: {places:?}");
    }
}

#[test]
fn asking_the_leaves_about_a_call_of_the_core_allocates_nothing() {
    // Every call of the core's own DLLs now asks the leaves first at
    // their places in the chains: that must stay free of allocations
    // (#390, #397).
    let _ = dlls();
    for (dll, name) in [("KERNEL32.dll", "GetTickCount"), ("USER32.dll", "PeekMessageW"), ("gdi32.dll", "BitBlt")] {
        let import = ImportName::ByName(name.into());
        let (answers, made) = crate::kernel::sized::TestHeap::counted(|| {
            (wide32_arg_count(dll, &import), arg_count32(dll, name), arg_count64(dll, &import), native32(dll, name).is_some())
        });
        assert_eq!(answers, (None, None, None, false), "{dll}!{name}");
        assert_eq!(made, 0, "{dll}!{name}");
        let lower = dll.to_ascii_lowercase();
        let (answers, made) = crate::kernel::sized::TestHeap::counted(|| {
            (
                late32_arg_count(dll, &import),
                named32_arg_count(dll, name),
                fallback32_arg_count(dll, name),
                ole_arg_count(&lower, name),
                nt6_arg_count(name),
                nt6_for_32_bit(name),
                ordinal_arg_count(dll, 1),
                apps_arg_count(name),
                comdlg_arg_count(name),
                xp_dialog_arg_count(name),
                uxtheme_arg_count(name),
                user_arg_count(name),
            )
        });
        assert_eq!(answers, (None, None, None, None, None, false, None, None, None, None, None, None), "{dll}!{name}");
        assert_eq!(made, 0, "{dll}!{name}: the other places");
    }
}

// GDI's metafiles record what USER32's DrawIcon draws (COMCTL32 serves
// DrawIcon; `win32::emfdc`'s tests).

fn gdi(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", &ImportName::ByName(name.into()), args, 0)
        .unwrap_or_else(|| panic!("{name} not handled"))
        .value
}

fn user(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &ImportName::ByName(name.into()), args, 0)
        .unwrap_or_else(|| panic!("{name} not handled"))
        .value
}

/// A metafile's file (GetEnhMetaFileBits).
fn bits_of(ctx: &ApiContext, memory: &mut Sparse, hemf: u32) -> Vec<u8> {
    let size = gdi(ctx, memory, "GetEnhMetaFileBits", &[hemf, 0, 0]);
    assert!(size > 0, "no metafile");
    let va = 0x0080_0000;
    assert_eq!(gdi(ctx, memory, "GetEnhMetaFileBits", &[hemf, size, va]), size);
    memory.read_bytes(va, size as usize).unwrap()
}

fn test_icon(ctx: &ApiContext, colour: u32) -> u32 {
    let icon = 0x0050_1234;
    let image = crate::win32::icon::IconImage { width: 4, height: 4, pixels: (0..16).map(|i| if i % 3 == 0 { None } else { Some(colour) }).collect() };
    ctx.shared.borrow_mut().gui.icons.insert(icon, crate::win32::icon::Icon { large: image.clone(), small: image });
    icon
}

#[test]
fn draw_icon_records_its_mask_and_colours() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let icon = test_icon(&ctx, 0xFF_0000);
    let hdc = gdi(&ctx, &mut memory, "CreateEnhMetaFileW", &[0, 0, 0, 0]);
    // DrawIcon: at the system's icon size, 32 x 32.
    assert_eq!(user(&ctx, &mut memory, "DrawIcon", &[hdc, 3, 4, icon]), 1);
    // DrawIconEx at 8 x 8, DI_NORMAL.
    assert_eq!(user(&ctx, &mut memory, "DrawIconEx", &[hdc, 10, 4, icon, 8, 8, 0, 0, 3]), 1);
    let hemf = gdi(&ctx, &mut memory, "CloseEnhMetaFile", &[hdc]);
    let records = emf::parse_all(&bits_of(&ctx, &mut memory, hemf));
    let b: Vec<(i32, i32, i32, i32, u32)> = records.iter().filter_map(|r| if let Record::Blt(b) = r { Some((b.dst[0], b.dst[1], b.dst[2], b.dst[3], b.rop)) } else { None }).collect();
    assert_eq!(b, vec![(3, 4, 32, 32, 0x0088_00C6), (3, 4, 32, 32, 0x0066_0046), (10, 4, 8, 8, 0x0088_00C6), (10, 4, 8, 8, 0x0066_0046)]);
}

// OLEAUT32's pictures (the com leaf) render an icon through USER32's
// DrawIconEx, which COMCTL32 serves (`win32::picture`'s tests).

/// What OLEPIC.EXE and OLEPIC32.EXE printed for a 2 x 2 icon file loaded
/// with OleLoadPicture and rendered 16 x 16 at (4, 4) on a white canvas
/// (#625, #893): "ico: type 3, 53x53 HIMETRIC, a handle" and "ico
/// rendered: 0; 0000ff 00ff00 / ff0000 ffffff, outside ffffff; map mode
/// 1" (red, green / blue, white as COLORREFs).
#[test]
fn an_icon_picture_renders_through_draw_icon_ex() {
    const IID: u32 = 0x1100;
    const OUT: u32 = 0x1200;
    const VALUE: u32 = 0x1300;
    // A 2 x 2 32-bit icon file: red, green / blue, white, all opaque
    // (its rows bottom first, BGRA; then the AND mask).
    let mut file = vec![0, 0, 1, 0, 1, 0, 2, 2, 0, 0, 1, 0, 32, 0, 64, 0, 0, 0, 22, 0, 0, 0];
    for v in [40u32, 2, 4] {
        file.extend(v.to_le_bytes());
    }
    file.extend([1, 0, 32, 0]);
    file.extend([0u8; 24]);
    file.extend([0xFF, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0xFF, 0xFF, 0, 0xFF, 0, 0xFF]);
    file.extend([0u8; 8]);
    for ptr in [4u32, 8] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = ptr == 8;
        let mut m = Sparse::new(ptr);
        let picture_call = |m: &mut Sparse, name: &str, args: &[u64]| crate::win32::picture::call(&ctx, m, name, args).unwrap_or_else(|| panic!("{name}"));
        let stream = crate::win32::storage::stream_on_bytes(&ctx, &mut m, file.clone());
        m.write_bytes(IID, &crate::win32::picture::IID_IPICTURE).unwrap();
        assert_eq!(picture_call(&mut m, "OleLoadPicture", &[u64::from(stream), file.len() as u64, 1, u64::from(IID), u64::from(OUT)]), 0);
        let picture = m.read_ptr(OUT).unwrap();
        assert_eq!(picture_call(&mut m, "Picture_get_Type", &[picture, u64::from(VALUE)]), 0);
        assert_eq!(m.read_bytes(VALUE, 2).unwrap(), [3, 0], "PICTYPE_ICON");
        let mut size = [0u32; 2];
        for (got, method) in size.iter_mut().zip(["Picture_get_Width", "Picture_get_Height"]) {
            assert_eq!(picture_call(&mut m, method, &[picture, u64::from(VALUE)]), 0);
            *got = m.read_u32(VALUE).unwrap();
        }
        assert_eq!(size, [53, 53], "HIMETRIC");
        assert_eq!(picture_call(&mut m, "Picture_get_Handle", &[picture, u64::from(VALUE)]), 0);
        assert_ne!(m.read_u32(VALUE), Some(0), "a handle");

        let dc = gdi(&ctx, &mut m, "CreateCompatibleDC", &[0]);
        let canvas = crate::win32::gdi::insert_bitmap(&ctx, crate::win32::gfx::Surface::new(48, 48, 32));
        gdi(&ctx, &mut m, "SelectObject", &[dc, canvas]);
        gdi(&ctx, &mut m, "PatBlt", &[dc, 0, 0, 48, 48, 0x00FF_0062]);
        let (w, h) = (u64::from(size[0]), i64::from(size[1]));
        let hr = picture_call(&mut m, "Picture_Render", &[picture, u64::from(dc), 4, 4, 16, 16, 0, h as u64, w, (-h) as u64, 0]);
        assert_eq!(hr, 0, "ptr {ptr}");
        let pixel = |m: &mut Sparse, x: u32, y: u32| gdi(&ctx, m, "GetPixel", &[dc, x, y]);
        // The quarters' middles (a quarter of the size in from each
        // corner), and a pixel outside the rectangle.
        let got = [pixel(&mut m, 8, 8), pixel(&mut m, 15, 8), pixel(&mut m, 8, 15), pixel(&mut m, 15, 15), pixel(&mut m, 2, 2)];
        assert_eq!(got, [0x0000FF, 0x00FF00, 0xFF0000, 0xFFFFFF, 0xFFFFFF], "ptr {ptr}: {got:06x?}");
        assert_eq!(gdi(&ctx, &mut m, "GetMapMode", &[dc]), 1, "MM_TEXT");
        picture_call(&mut m, "Picture_Release", &[picture]);
    }
}

// The App Center's rows (#613): an installed program's uninstall entry
// names its icon (`installed_programs`), SHELL32's ExtractIconEx (the
// core) reads it from the program file, not loaded, and the row draws it
// 40 x 40 with USER32's DrawIconEx (COMCTL32).

/// An icon image's DIB, `side` pixels, every pixel `rgb` and opaque.
fn icon_dib(side: i32, rgb: u32) -> Vec<u8> {
    let mut out = Vec::new();
    for value in [40u32, side as u32, (side * 2) as u32] {
        out.extend(value.to_le_bytes());
    }
    out.extend([1, 0, 32, 0]);
    out.extend([0u8; 24]);
    for _ in 0..side * side {
        out.extend([rgb as u8, (rgb >> 8) as u8, (rgb >> 16) as u8, 0xFF]);
    }
    out.extend(vec![0u8; ((side as usize + 31) / 32) * 4 * side as usize]);
    out
}

/// A program file whose icon groups (RT_GROUP_ICON 1, 2, ...) each have
/// a 16- and a 32-pixel image of the colours given.
fn program_with_icons(groups: &[(u32, u32)]) -> Vec<u8> {
    let mut resources = Vec::new();
    for (g, &(small, large)) in groups.iter().enumerate() {
        let mut group = vec![0, 0, 1, 0, 2, 0];
        for (i, (side, rgb)) in [(16, small), (32, large)].into_iter().enumerate() {
            let id = (g * 2 + i + 1) as u32;
            let dib = icon_dib(side, rgb);
            group.extend([side as u8, side as u8, 0, 0, 1, 0, 32, 0]);
            group.extend((dib.len() as u32).to_le_bytes());
            group.extend((id as u16).to_le_bytes());
            resources.push((3, id, dib));
        }
        resources.push((14, g as u32 + 1, group));
    }
    crate::kernel::resources::testing::image_with(true, &resources)
}

#[test]
fn the_app_centers_rows_show_a_programs_own_icons() {
    use installed_programs::{Value, VIEWS};
    let root = crate::win32::crt::TestDir::drive("app-center-icons").kept();
    let folder = root.join("Program Files").join("App");
    std::fs::create_dir_all(&folder).unwrap();
    // The program: two groups; its uninstaller: one of its own.
    std::fs::write(folder.join("app.exe"), program_with_icons(&[(0x102030, 0x2040C0), (0x405060, 0x30A050)])).unwrap();
    std::fs::write(folder.join("uninstall.exe"), program_with_icons(&[(0x708090, 0xC08010)])).unwrap();
    std::fs::write(folder.join("plain.exe"), crate::kernel::resources::testing::image_with(true, &[])).unwrap();
    let ctx = ApiContext::default();
    let mut m = Sparse::new(8);
    let shell = |m: &mut Sparse, name: &str, args: &[u32]| {
        crate::win32::dispatch_with_memory(&ctx, m, "SHELL32.dll", &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name} not handled")).value
    };
    let dc = gdi(&ctx, &mut m, "CreateCompatibleDC", &[0]);
    let canvas = crate::win32::gdi::insert_bitmap(&ctx, crate::win32::gfx::Surface::new(48, 48, 32));
    gdi(&ctx, &mut m, "SelectObject", &[dc, canvas]);
    let uninstall = ("UninstallString", "\"C:\\Program Files\\App\\uninstall.exe\" /allusers");
    // (DisplayIcon, the large and small colours as COLORREFs, or no icon.)
    let cases: [(Option<&str>, &str, Option<(u32, u32)>); 5] = [
        (Some("C:\\Program Files\\App\\app.exe"), uninstall.1, Some((0xC04020, 0x302010))),
        (Some("\"C:\\Program Files\\App\\app.exe\",1"), uninstall.1, Some((0x50A030, 0x605040))),
        (None, uninstall.1, Some((0x1080C0, 0x908070))),
        // No icon: the row's default (the App Center's letter tile).
        (Some("C:\\Program Files\\App\\plain.exe"), uninstall.1, None),
        (None, "MsiExec.exe /X{23170F69-40C1-2702-2301-000001000000}", None),
    ];
    for (display_icon, command, want) in cases {
        let mut values = vec![("DisplayName".to_string(), Value::Text("App".into())), (uninstall.0.to_string(), Value::Text(command.into()))];
        if let Some(icon) = display_icon {
            values.push(("DisplayIcon".into(), Value::Text(icon.into())));
        }
        let program = installed_programs::from_values("App", &values, VIEWS[0]).unwrap();
        let what = format!("{display_icon:?} {command}");
        let Some((file, index)) = program.icon_file() else {
            assert_eq!(want, None, "{what}");
            continue;
        };
        unicode_path(&mut m, 0x4000, &file);
        m.write_u64(0x5000, 0xAAAA).unwrap();
        m.write_u64(0x5008, 0xBBBB).unwrap();
        let n = shell(&mut m, "ExtractIconExW", &[0x4000, index as u32, 0x5000, 0x5008, 1]);
        let (large, small) = (m.read_u64(0x5000).unwrap() as u32, m.read_u64(0x5008).unwrap() as u32);
        let Some((large_colour, small_colour)) = want else {
            assert_eq!((n, large, small), (0, 0, 0), "{what}: no icons, null handles");
            continue;
        };
        assert_eq!(n, 1, "{what}");
        // The system's sizes: 32 x 32 and 16 x 16.
        for (handle, side) in [(large, 32), (small, 16)] {
            let icon = ctx.shared.borrow().gui.icons.get(&handle).cloned().expect("an icon");
            let image = if side == 32 { icon.large } else { icon.small };
            assert_eq!((image.width, image.height), (side, side), "{what}");
        }
        // The row: a white card, the large icon drawn 40 x 40 at (4, 4)
        // (DrawIconEx, DI_NORMAL), as the App Center's rows draw it.
        gdi(&ctx, &mut m, "PatBlt", &[dc, 0, 0, 48, 48, 0x00FF_0062]);
        assert_eq!(user(&ctx, &mut m, "DrawIconEx", &[dc, 4, 4, large, 40, 40, 0, 0, 3]), 1);
        let pixel = |m: &mut Sparse, x: u32, y: u32| gdi(&ctx, m, "GetPixel", &[dc, x, y]);
        let got = [pixel(&mut m, 4, 4), pixel(&mut m, 24, 24), pixel(&mut m, 43, 43), pixel(&mut m, 3, 3), pixel(&mut m, 44, 44)];
        assert_eq!(got, [large_colour, large_colour, large_colour, 0xFFFFFF, 0xFFFFFF], "{what}: {got:06x?}");
        // The small one with no size: its own, 16 x 16; with
        // DI_DEFAULTSIZE, the system's 32 x 32.
        gdi(&ctx, &mut m, "PatBlt", &[dc, 0, 0, 48, 48, 0x00FF_0062]);
        assert_eq!(user(&ctx, &mut m, "DrawIconEx", &[dc, 0, 0, small, 0, 0, 0, 0, 3]), 1);
        assert_eq!([pixel(&mut m, 0, 0), pixel(&mut m, 15, 15), pixel(&mut m, 16, 16)], [small_colour, small_colour, 0xFFFFFF], "{what}");
        gdi(&ctx, &mut m, "PatBlt", &[dc, 0, 0, 48, 48, 0x00FF_0062]);
        assert_eq!(user(&ctx, &mut m, "DrawIconEx", &[dc, 0, 0, small, 0, 0, 0, 0, 0xB]), 1);
        assert_eq!([pixel(&mut m, 31, 31), pixel(&mut m, 32, 32)], [small_colour, 0xFFFFFF], "{what}");
    }
}

fn unicode_path(m: &mut Sparse, va: u32, path: &str) {
    let mut bytes: Vec<u8> = path.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    bytes.extend([0, 0]);
    m.write_bytes(va, &bytes).unwrap();
}

// Argument counts the core's chains get from the leaves (`win32`'s,
// `win32::x86`'s, `win32::nt6`'s and `win32::x64`'s tests).

#[test]
fn stdcall_argument_counts_of_the_leaves_match_windows() {
    let count = |dll: &str, name: &str| crate::win32::arg_count(dll, &ImportName::ByName(name.into()));
    assert_eq!(count("COMCTL32.dll", "ImageList_GetBkColor"), Some(1));
    assert_eq!(count("COMCTL32.dll", "ImageList_SetBkColor"), Some(2));
    // An import of 32-bit Firefox the 64-bit path had (#166).
    let ctx = ApiContext::default();
    let import = ImportName::ByName("CertOpenStore".into());
    assert_eq!(crate::kernel::syscall::SystemCalls::arg_count(&ctx, "crypt32.dll", &import), Some(5));
    // NT 6's functions of the network and CRYPT32: one count each.
    for name in ["InternetQueryOptionW", "DnsQuery_A", "CertOpenStore", "InternetGetConnectedStateExW", "NotifyIpInterfaceChange"] {
        assert!(crate::win32::nt6::arg_count(name).is_some(), "{name}");
    }
    assert_eq!(crate::win32::nt6::arg_count("DnsQuery_A"), Some(6));
    assert_eq!(crate::win32::nt6::arg_count("NotifyIpInterfaceChange"), Some(5));
}

#[test]
fn set_window_subclass_code_arguments_are_arguments_it_has() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let indices = crate::win32::x64::code_args("SetWindowSubclass", &[0; 8]);
    assert!(!indices.is_empty());
    let count = crate::win32::x64::arg_count(&ctx, "COMCTL32.dll", &ImportName::ByName("SetWindowSubclass".into())).expect("SetWindowSubclass is implemented");
    assert!(indices.iter().all(|&index| index < count), "{indices:?} of {count}");
}

// A 64-bit program's subclass (`win32::x64`'s tests of wide data).

/// A pointer above 4 GiB whose low half, 0x42, is a value of its own.
const DATA: u64 = 0x1_0000_0042;
/// Two more: a wParam and an lParam.
const WPARAM: u64 = 0x1_0000_0011;
const LPARAM: u64 = 0x2_0000_0022;
const HWND: u32 = 0x10;
const PROC: u32 = 0x0040_1000;
const WM_USER: u64 = 0x400;

fn memory() -> (ApiContext, crate::win32::nt6::testing::Calls) {
    let (ctx, sparse) = crate::win32::nt6::testing::x64();
    (ctx, crate::win32::nt6::testing::Calls::new(sparse))
}

/// The subsystem's procedures of subclassed windows and dialogs.
fn with_builtin(ctx: ApiContext) -> ApiContext {
    let procs = [(0x7000, "OTW_SubclassProc"), (0x7100, "DefDlgProcA")];
    ApiContext {
        builtin: alloc::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        procs: alloc::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        ..ctx
    }
}

fn call(ctx: &ApiContext, memory: &mut crate::win32::nt6::testing::Calls, dll: &str, name: &str, args: &[u64]) -> u64 {
    let args = crate::kernel::syscall::Args::new(args.to_vec(), true);
    let outcome = crate::win32::x64::call(ctx, memory, dll, &ImportName::ByName(name.into()), &args, 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn window(ctx: &ApiContext, hwnd: u32, class: &str, extra: usize) {
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
        hwnd,
        class: class.into(),
        wndproc: PROC,
        visible: true,
        width: 100,
        height: 100,
        extra: vec![0; extra],
        ..Default::default()
    });
}

/// The arguments of the last call of `proc_va` with message `msg`.
fn called_with(memory: &crate::win32::nt6::testing::Calls, proc_va: u32, msg: u64) -> Vec<u64> {
    memory
        .calls
        .iter()
        .rev()
        .find(|(at, args)| *at == u64::from(proc_va) && args.get(1) == Some(&msg))
        .map(|(_, args)| args.clone())
        .unwrap_or_else(|| panic!("{proc_va:#x} is called with {msg:#x}: {:x?}", memory.calls))
}

#[test]
fn a_subclass_keeps_its_id_and_reference_data_whole_and_gets_its_messages_whole() {
    let (ctx, mut memory) = memory();
    // The subsystem's procedure of subclassed windows.
    let ctx = with_builtin(ctx);
    window(&ctx, HWND, "Plain", 0);
    const SUBCLASS: u32 = 0x0040_8000;
    const ID: u64 = 0x1_0000_0007;
    assert_eq!(call(&ctx, &mut memory, "COMCTL32.dll", "SetWindowSubclass", &[u64::from(HWND), u64::from(SUBCLASS), ID, DATA]), 1);
    call(&ctx, &mut memory, "USER32.dll", "SendMessageW", &[u64::from(HWND), WM_USER, WPARAM, LPARAM]);
    assert_eq!(called_with(&memory, SUBCLASS, WM_USER), [u64::from(HWND), WM_USER, WPARAM, LPARAM, ID, DATA]);
    let out: u32 = 0x9000;
    memory.write_bytes(out, &[0xAA; 8]).unwrap();
    assert_eq!(call(&ctx, &mut memory, "COMCTL32.dll", "GetWindowSubclass", &[u64::from(HWND), u64::from(SUBCLASS), ID, u64::from(out)]), 1);
    assert_eq!(memory.read_u64(out), Some(DATA));
    // Its id is the whole one: the low half is another subclass.
    assert_eq!(call(&ctx, &mut memory, "COMCTL32.dll", "RemoveWindowSubclass", &[u64::from(HWND), u64::from(SUBCLASS), 7]), 0);
    assert_eq!(call(&ctx, &mut memory, "COMCTL32.dll", "RemoveWindowSubclass", &[u64::from(HWND), u64::from(SUBCLASS), ID]), 1);
}

// MSI's and the cabinet's jobs (`win32::jobs`'s tests).

#[test]
fn job_functions_are_found_by_name_and_ordinal() {
    use crate::win32::jobs::{arg_count, find};
    assert_eq!(find("Cabinet.dll", "#22").map(|a| a.name), Some("FDICopy"));
    assert_eq!(find("msi.dll", "#88").map(|a| a.name), Some("MsiInstallProductW"));
    assert_eq!(find("MSI.DLL", "MsiConfigureProductExW").map(|a| a.pops), Some(16));
    assert!(find("msi.dll", "MsiCloseHandle").is_none());
    assert_eq!(arg_count("Start:FDICopy"), Some(1));
}

// The Windows Runtime class OTW has (`winrt`), asked for through NTDLL's
// RoGetActivationFactory with a C++/WinRT string (`win32::nt`'s tests).

#[test]
fn a_registered_runtime_class_gives_its_activation_factory() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x64();
    let class = "Windows.UI.ViewManagement.UISettings";
    let units: Vec<u8> = class.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let _ = memory.write_bytes(0x2000, &units);
    let _ = memory.write_u32(0x1000, 0);
    let _ = memory.write_u32(0x1004, class.len() as u32);
    let _ = memory.write_u64(0x1010, 0x2000);
    let _ = memory.write_bytes(0x4000, &crate::win32::shell::parse_guid("00000035-0000-0000-c000-000000000046").unwrap());
    let _ = memory.write_u64(0x4100, 0x77);
    let before = crate::win32::nt::call(&ctx, &mut memory, "RoGetActivationFactory", &[0x1000, 0x4000, 0x4100]).unwrap();
    assert_eq!(before.wide, Some(0x8004_01F0));
    assert_eq!(memory.read_u64(0x4100), Some(0));
    assert_eq!(crate::win32::nt::call(&ctx, &mut memory, "RoInitialize", &[1]).unwrap().wide, Some(0));
    let got = crate::win32::nt::call(&ctx, &mut memory, "RoGetActivationFactory", &[0x1000, 0x4000, 0x4100]).unwrap();
    assert_eq!(got.wide, Some(0));
    assert_ne!(memory.read_u64(0x4100), Some(0));
    crate::win32::nt6::call(&ctx, &mut memory, "RoUninitialize", &[]).unwrap();
    let after = crate::win32::nt::call(&ctx, &mut memory, "RoGetActivationFactory", &[0x1000, 0x4000, 0x4100]).unwrap();
    assert_eq!(after.wide, Some(0x8004_01F0));
}
