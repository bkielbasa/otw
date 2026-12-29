//! SetDllDirectory's folder in the DLL search, and a child's from its
//! parent (#2145), as `crt2145.c` measured it on Windows (Server 2025 and
//! 2022, x64 and x86): a child imports a DLL from its parent's DLL
//! directory, answers it in GetDllDirectory and hands it on; GIMP's
//! plug-ins (`lib\gimp\3.0\plug-ins\NAME\NAME.exe`) find libgimp in
//! GIMP's `bin` so.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::find_dll;
use crate::kernel::pe::testing::pe;
use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory, LaunchOptions};

const PLUG_IN: &[u8] = b"C:\\GIMP\\lib\\gimp\\3.0\\plug-ins\\sphere\\sphere.exe";
const LIBGIMP: &str = "libgimp-3.0-0.dll";

fn found(ctx: &ApiContext) -> bool {
    find_dll(ctx, LIBGIMP, None, &mut |_| false, false).is_some()
}

fn plug_in(ctx: &ApiContext) {
    ctx.shared.borrow_mut().program_path = PLUG_IN.to_vec();
    ctx.shared.borrow_mut().current_dir = b"C:\\".to_vec();
}

fn set_dll_directory(ctx: &ApiContext, folder: &str) {
    let mut memory = Sparse::new(8);
    let text: Vec<u8> = folder.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    memory.write_bytes(0x1000, &text).unwrap();
    assert_eq!(crate::win32::smallapi::set_dll_directory(ctx, &mut memory, 0x1000, true), 1);
}

fn drive() -> std::path::PathBuf {
    let root = crate::win32::crt::TestDir::drive("dll-directory").kept();
    std::fs::create_dir_all(root.join("GIMP/bin")).unwrap();
    std::fs::create_dir_all(root.join("GIMP/lib/gimp/3.0/plug-ins/sphere")).unwrap();
    std::fs::write(root.join("GIMP/bin").join(LIBGIMP), pe(true, true, &[], &["gimp_main"])).unwrap();
    root
}

#[test]
fn a_dll_is_found_in_the_folder_set_dll_directory_names() {
    let _root = drive();
    let ctx = ApiContext::default();
    plug_in(&ctx);
    assert!(!found(&ctx), "not in the program's folder");
    set_dll_directory(&ctx, "C:\\GIMP\\bin");
    assert!(found(&ctx));
}

#[test]
fn a_child_and_its_child_search_their_parents_dll_directory() {
    let _root = drive();
    let gimp = ApiContext::default();
    gimp.shared.borrow_mut().program_path = b"C:\\GIMP\\bin\\gimp-3.2.exe".to_vec();
    set_dll_directory(&gimp, "C:\\GIMP\\bin");
    let start = |parent: &ApiContext| {
        let mut child = crate::win32::spawn::prepare(parent, PLUG_IN, b"sphere.exe", b"C:\\", LaunchOptions::default(), false);
        let ctx = ApiContext { shared: child.state(), ..ApiContext::default() };
        plug_in(&ctx);
        ctx
    };
    let child = start(&gimp);
    assert_eq!(crate::win32::smallapi::dll_directory(&child), Some("C:\\GIMP\\bin".encode_utf16().collect()));
    assert!(found(&child));
    // GLib's helper between GIMP and the plug-in hands it on.
    assert!(found(&start(&child)));
    // Set to none in the parent: a child started afterwards has none.
    let mut memory = Sparse::new(8);
    assert_eq!(crate::win32::smallapi::set_dll_directory(&gimp, &mut memory, 0, true), 1);
    assert!(!found(&start(&gimp)));
}

/// Memory that maps each DLL at its preferred base.
struct Mapped(Sparse);

impl GuestMemory for Mapped {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.0.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.0.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.0.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.0.ptr_size()
    }
    fn map_region(&mut self, preferred: u32, _size: u32) -> Option<u32> {
        Some(preferred)
    }
}

/// A 32-bit or 64-bit process calling KERNEL32's wide module functions.
struct Loader {
    ctx: ApiContext,
    memory: Mapped,
    is64: bool,
}

impl Loader {
    fn new(is64: bool, program: &str, current: &str) -> Self {
        let ctx = ApiContext::default();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = is64;
            shared.needs_nt = true;
            shared.program_path = program.as_bytes().to_vec();
            shared.current_dir = current.as_bytes().to_vec();
        }
        Self { ctx, memory: Mapped(Sparse::new(if is64 { 8 } else { 4 })), is64 }
    }

    fn wide(&mut self, at: u32, text: &str) -> u64 {
        let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        self.memory.write_bytes(at, &bytes).unwrap();
        u64::from(at)
    }

    fn k32(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
        self.ctx.shared.borrow_mut().last_error = 57005;
        let args = Args::new(args.to_vec(), self.is64);
        let outcome = SystemCalls::call(&self.ctx, &mut self.memory, "KERNEL32.dll", &ImportName::ByName(name.into()), &args, 0).unwrap();
        (outcome.wide.unwrap_or(u64::from(outcome.value)), self.ctx.shared.borrow().last_error)
    }

    fn load(&mut self, name: &str) -> Result<u64, u32> {
        let at = self.wide(0x2_0000, name);
        let (handle, error) = self.k32("LoadLibraryW", &[at]);
        if handle == 0 { Err(error) } else { Ok(handle) }
    }

    fn handle(&mut self, name: &str) -> Result<u64, u32> {
        let at = self.wide(0x2_0000, name);
        let (handle, error) = self.k32("GetModuleHandleW", &[at]);
        if handle == 0 { Err(error) } else { Ok(handle) }
    }

    fn file_name(&mut self, module: u64) -> String {
        let out = 0x2_1000u32;
        let (len, _) = self.k32("GetModuleFileNameW", &[module, u64::from(out), 260]);
        let bytes = self.memory.read_bytes(out, len as usize * 2).unwrap();
        let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&units)
    }
}

/// #2688 (`sxs2653.c`, run 52441926722): `LoadLibraryW` strips a trailing
/// dot after deciding whether to add `.dll` (`leaf.dll.` is `leaf.dll`,
/// `leaf.` has no `.dll`) and searches the DLL search folders for a
/// relative path (`.\leaf.dll`, `sub\leaf.dll`), giving the module its
/// clean full path and one handle however it is asked for.
#[test]
fn load_library_strips_a_trailing_dot_and_searches_relative_paths() {
    for is64 in [true, false] {
        let drive = crate::win32::crt::TestDir::drive(&format!("load2688-{is64}"));
        for folder in ["t2688/app/sub", "t2688/app/asm.x", "t2688/cur", "t2688/path"] {
            std::fs::create_dir_all(drive.join(folder)).unwrap();
        }
        let dll_at = |base: u32| {
            let mut bytes = pe(is64, true, &[], &["leafwho"]);
            let at = 0x58 + if is64 { 24 } else { 28 };
            bytes[at..at + 4].copy_from_slice(&base.to_le_bytes());
            bytes
        };
        std::fs::write(drive.join("t2688/app/leaf.dll"), dll_at(0x2100_0000)).unwrap();
        std::fs::write(drive.join("t2688/app/bare"), dll_at(0x2200_0000)).unwrap();
        std::fs::write(drive.join("t2688/app/sub/deep.dll"), dll_at(0x2300_0000)).unwrap();
        std::fs::write(drive.join("t2688/path/onpath.dll"), dll_at(0x2400_0000)).unwrap();

        // From the program's own folder: `.\leaf.dll` first gives a clean
        // GetModuleFileNameW and one module handle for all spellings.
        let mut p = Loader::new(is64, "C:\\t2688\\app\\dyn.exe", "C:\\t2688\\app");
        let h = p.load(".\\leaf.dll").expect(".\\leaf.dll in the program's folder");
        assert_eq!(p.file_name(h), "C:\\t2688\\app\\leaf.dll", "is64 {is64}");
        for name in ["leaf.dll", "leaf", "leaf.dll.", "./leaf.dll", "C:\\t2688\\app\\.\\leaf.dll."] {
            assert_eq!(p.load(name), Ok(h), "{name}, is64 {is64}");
        }
        assert_eq!(p.ctx.modules.borrow().len(), 1, "one loaded module, is64 {is64}");
        assert_eq!(p.handle("leaf.dll."), Ok(h));
        assert_eq!(p.handle("leaf.dll"), Ok(h));

        // `leaf.` and `kernel32.` ask for files with no extension, not `.dll`.
        assert_eq!(p.load("leaf."), Err(126), "leaf. while leaf.dll is loaded, is64 {is64}");
        assert_eq!(p.handle("leaf."), Err(126), "GetModuleHandle(leaf.), is64 {is64}");
        assert_eq!(p.load("kernel32."), Err(126), "kernel32., is64 {is64}");
        assert_eq!(p.handle("kernel32."), Err(126), "GetModuleHandle(kernel32.), is64 {is64}");
        let k32 = p.handle("kernel32.dll").unwrap();
        assert_eq!(p.load("kernel32.dll."), Ok(k32));
        assert_eq!(p.handle("kernel32.dll."), Ok(k32));
        let bare = p.load("bare.").expect("extensionless file with trailing dot");
        assert_eq!(p.file_name(bare), "C:\\t2688\\app\\bare");
        assert_eq!(p.load("bare"), Err(126), "bare appends .dll");

        // From an empty current folder elsewhere: `leaf.dll.`, `.\leaf.dll`,
        // `sub\deep.dll`, and `.\onpath.dll` on PATH are all found cleanly.
        let mut p = Loader::new(is64, "C:\\t2688\\app\\dyn.exe", "C:\\t2688\\cur");
        crate::win32::env::set(&p.ctx, "PATH", Some("C:\\t2688\\path"));
        let by_dot = p.load("leaf.dll.").expect("leaf.dll. from empty current dir");
        assert_eq!(p.file_name(by_dot), "C:\\t2688\\app\\leaf.dll", "is64 {is64}");
        assert_eq!(p.load(".\\leaf.dll"), Ok(by_dot), ".\\leaf.dll shares the handle, is64 {is64}");
        let mut p2 = Loader::new(is64, "C:\\t2688\\app\\dyn.exe", "C:\\t2688\\cur");
        crate::win32::env::set(&p2.ctx, "PATH", Some("C:\\t2688\\path"));
        let by_rel = p2.load(".\\leaf.dll").expect(".\\leaf.dll from empty current dir");
        assert_eq!(p2.file_name(by_rel), "C:\\t2688\\app\\leaf.dll", "is64 {is64}");
        let deep = p2.load("sub\\deep.dll").expect("sub\\deep.dll from empty current dir");
        assert_eq!(p2.file_name(deep), "C:\\t2688\\app\\sub\\deep.dll");
        let onpath = p2.load(".\\onpath.dll").expect(".\\onpath.dll on PATH");
        assert_eq!(p2.file_name(onpath), "C:\\t2688\\path\\onpath.dll");

        // With an active SxS assembly listing `leaf.dll`: neither `leaf.dll.`
        // nor `.\leaf.dll` is redirected to the assembly.
        let arch = if is64 { "amd64" } else { "x86" };
        let exe = pe(is64, false, &[], &[]);
        std::fs::write(drive.join("t2688/app/dyn.exe"), &exe).unwrap();
        std::fs::write(
            drive.join("t2688/app/dyn.exe.manifest"),
            format!("<assembly xmlns='urn:schemas-microsoft-com:asm.v1' manifestVersion='1.0'><dependency><dependentAssembly><assemblyIdentity type='win32' name='asm.x' version='1.0.0.0' processorArchitecture='{arch}'/></dependentAssembly></dependency></assembly>"),
        ).unwrap();
        std::fs::write(drive.join("t2688/app/asm.x/leaf.dll"), dll_at(0x2500_0000)).unwrap();
        std::fs::write(
            drive.join("t2688/app/asm.x/asm.x.manifest"),
            format!("<assembly xmlns='urn:schemas-microsoft-com:asm.v1' manifestVersion='1.0'><assemblyIdentity type='win32' name='asm.x' version='1.0.0.0' processorArchitecture='{arch}'/><file name='leaf.dll'/></assembly>"),
        ).unwrap();
        let image = crate::kernel::pe::PeImage::parse(exe).unwrap();
        let mut sxs_p = Loader::new(is64, "C:\\t2688\\app\\dyn.exe", "C:\\t2688\\cur");
        crate::win32::sxs::program_starts(&sxs_p.ctx, &image, b"C:\\t2688\\app\\dyn.exe");
        let sxs_h = sxs_p.load("leaf.dll").unwrap();
        assert_eq!(sxs_p.file_name(sxs_h), "C:\\t2688\\app\\asm.x\\leaf.dll");
        let app_h = sxs_p.load("leaf.dll.").expect("beside program, not SxS");
        assert_ne!(app_h, sxs_h);
        assert_eq!(sxs_p.file_name(app_h), "C:\\t2688\\app\\leaf.dll");
        assert_eq!(sxs_p.load(".\\leaf.dll"), Ok(app_h), "same non-SxS module");

        // Remove the copy beside the program: SxS has its own, `leaf.dll.`
        // and `.\leaf.dll` find nothing.
        std::fs::remove_file(drive.join("t2688/app/leaf.dll")).unwrap();
        let mut only_sxs = Loader::new(is64, "C:\\t2688\\app\\dyn.exe", "C:\\t2688\\cur");
        crate::win32::sxs::program_starts(&only_sxs.ctx, &image, b"C:\\t2688\\app\\dyn.exe");
        assert_eq!(only_sxs.load("leaf.dll."), Err(126));
        assert_eq!(only_sxs.load(".\\leaf.dll"), Err(126));
        assert!(only_sxs.load("leaf.dll").is_ok());
    }
}
