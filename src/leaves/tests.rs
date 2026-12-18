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
    assert_eq!(names, ["dwrite", "usp10", "gdiplus", "wic", "audio", "opengl", "d3d11", "msi", "net", "crypto", "comctl", "shell", "com"]);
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
        ];
        assert!(places.iter().all(|&leaves| leaves <= 1), "{dll}!{name}: {places:?}");
        assert!(places.iter().any(|&leaves| leaves == 1), "{dll}!{name}: no leaf serves it");
        // A 32-bit program's call goes to one place.
        let for_32_bit = places[0] + places[1] + places[3] + places[4] + places[5] + places[6] + places[7];
        assert!(for_32_bit <= 1 || (places[7] == 1 && for_32_bit == 2), "{dll}!{name}: {places:?}");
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
            )
        });
        assert_eq!(answers, (None, None, None, None, None, false, None), "{dll}!{name}");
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
    let got = crate::win32::nt::call(&ctx, &mut memory, "RoGetActivationFactory", &[0x1000, 0x4000, 0x4100]).unwrap();
    assert_eq!(got.wide, Some(0));
    assert_ne!(memory.read_u64(0x4100), Some(0));
}
