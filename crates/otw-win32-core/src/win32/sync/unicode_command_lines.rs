//! Tests of Unicode command lines (#726).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::Sparse, unicode, ApiContext, GuestMemory, LaunchOptions, Launcher, LauncherSlot};

const LINE: &str = "\"C:\\Programy\\Żółw\\app.exe\" \"C:\\Dane\\Zażółć 漢字 🐢.txt\" /D=C:\\Programy\\Żółw";
pub(super) const ARG: u32 = 0x0001_0000;
pub(super) const ARG2: u32 = 0x0001_4000;
pub(super) const OUT: u32 = 0x0002_0000;
const NARROW: u32 = 0x0003_0000;

thread_local! {
    static STARTED: std::cell::RefCell<Vec<(String, String, String)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Records what it is asked to start (path, command line, folder: as
/// OTW keeps them, UTF-8).
struct Recorder;

impl Launcher for Recorder {
    fn start(&self, _parent: &ApiContext, path: &[u8], command_line: &[u8], directory: &[u8], _options: LaunchOptions) -> Result<u32, String> {
        let text = |bytes: &[u8]| String::from_utf8(bytes.to_vec()).unwrap_or_else(|_| panic!("not UTF-8: {bytes:x?}"));
        STARTED.with(|s| s.borrow_mut().push((text(path), text(command_line), text(directory))));
        Ok(0x7A6)
    }
}

pub(super) struct Program {
    pub(super) ctx: ApiContext,
    pub(super) memory: Sparse,
    x64: bool,
    pub(super) root: std::path::PathBuf,
}

impl Program {
    pub(super) fn new(tag: &str, x64: bool) -> Self {
        let root = crate::win32::crt::TestDir::drive(&format!("unicmd-{tag}-{}", if x64 { 64 } else { 32 })).kept();
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        STARTED.with(|s| s.borrow_mut().clear());
        Self { ctx, memory: Sparse::new(if x64 { 8 } else { 4 }), x64, root }
    }

    /// A process started with `line`: whole for the W readers, the
    /// code page's form at its narrow pointer (as the loader places
    /// them, `Image::load`).
    fn started_with(tag: &str, x64: bool, line: &str) -> Self {
        let mut p = Self::new(tag, x64);
        let narrow = unicode::string_to_cp(line);
        let _ = p.memory.write_bytes(NARROW, &[narrow.as_slice(), &[0]].concat());
        p.ctx.command_line_va = NARROW;
        p.ctx.shared.borrow_mut().command_line = line.to_string();
        p
    }

    pub(super) fn call(&mut self, dll: &str, name: &str, args: &[u32]) -> u32 {
        let import = ImportName::ByName(name.into());
        let args = if self.x64 { Args::new(args.iter().map(|&a| u64::from(a)).collect(), true) } else { Args::narrow(args) };
        SystemCalls::call(&self.ctx, &mut self.memory, dll, &import, &args, 0).unwrap_or_else(|| panic!("{name} not handled")).value
    }

    pub(super) fn wide(&mut self, va: u32, text: &str) -> u32 {
        unicode::write_wide(&mut self.memory, va, &text.encode_utf16().collect::<Vec<_>>(), true);
        va
    }

    pub(super) fn read_wide(&mut self, va: u32) -> String {
        String::from_utf16_lossy(&unicode::read_wstr(&mut self.memory, va))
    }

    fn read_narrow(&mut self, va: u32) -> Vec<u8> {
        crate::win32::read_cstr(&mut self.memory, va)
    }

    fn ptr(&mut self, va: u32) -> u32 {
        self.memory.read_ptr(va).unwrap_or(0) as u32
    }

    /// The strings of an argv-style list at `list`, `count` of them.
    fn wide_list(&mut self, list: u32, count: u32) -> Vec<String> {
        let size = self.memory.ptr_size();
        (0..count).map(|i| { let at = self.ptr(list + i * size); self.read_wide(at) }).collect()
    }

    pub(super) fn launches(&mut self) {
        self.ctx.shared.borrow_mut().launcher = LauncherSlot(Some(std::rc::Rc::new(Recorder)));
    }
}

fn both(test: impl Fn(bool)) {
    for x64 in [false, true] {
        test(x64);
    }
}

pub(super) fn started() -> Vec<(String, String, String)> {
    STARTED.with(|s| s.borrow().clone())
}

#[test]
fn create_process_w_starts_the_program_with_its_command_line_whole() {
    both(|x64| {
        let mut p = Program::new("cpw", x64);
        std::fs::create_dir_all(p.root.join("Programy/Żółw")).unwrap();
        std::fs::create_dir_all(p.root.join("Dane")).unwrap();
        std::fs::write(p.root.join("Programy/Żółw/app.exe"), b"MZ").unwrap();
        p.launches();
        let (line, folder) = (p.wide(ARG, LINE), p.wide(ARG2, "C:\\Dane"));
        let made = p.call("KERNEL32.dll", "CreateProcessW", &[0, line, 0, 0, 0, 0, 0, folder, OUT + 0x100, OUT]);
        assert_eq!(made, 1, "error {}", p.ctx.shared.borrow().last_error);
        let started = started();
        assert_eq!(started.len(), 1);
        assert_eq!(started[0].0, "C:\\Programy\\Żółw\\app.exe", "found by its name whole");
        assert_eq!(started[0].1, LINE, "the command line whole");
        assert_eq!(started[0].2, "C:\\Dane");
    });
}

#[test]
fn create_process_a_takes_its_command_line_in_the_code_page() {
    both(|x64| {
        let mut p = Program::new("cpa", x64);
        std::fs::create_dir_all(p.root.join("Café")).unwrap();
        std::fs::write(p.root.join("Café/app.exe"), b"MZ").unwrap();
        p.launches();
        // Windows-1252: é is 0xE9, ï 0xEF.
        let _ = p.memory.write_bytes(ARG, b"\"C:\\Caf\xe9\\app.exe\" na\xefve.txt\0");
        assert_eq!(p.call("KERNEL32.dll", "CreateProcessA", &[0, ARG, 0, 0, 0, 0, 0, 0, OUT + 0x100, OUT]), 1);
        let started = started();
        assert_eq!(started[0].0, "C:\\Café\\app.exe");
        assert_eq!(started[0].1, "\"C:\\Café\\app.exe\" naïve.txt");
    });
}

/// A linker's command line with many objects, and a PATH, are longer than
/// 4096 bytes: neither is cut (#2963).
#[test]
fn create_process_a_takes_long_command_lines_and_environments_whole() {
    both(|x64| {
        let mut p = Program::new("cpl", x64);
        std::fs::write(p.root.join("ld.exe"), b"MZ").unwrap();
        p.launches();
        let line = format!("C:\\ld.exe{}", " C:\\objects\\file.o".repeat(600));
        let _ = p.memory.write_bytes(ARG, format!("{line}\0").as_bytes());
        assert_eq!(p.call("KERNEL32.dll", "CreateProcessA", &[0, ARG, 0, 0, 0, 0, 0, 0, OUT + 0x100, OUT]), 1);
        assert_eq!(started()[0].1, line);
        let path = "C:\\folder;".repeat(1000);
        let _ = p.memory.write_bytes(ARG, b"LONGPATH\0");
        let _ = p.memory.write_bytes(ARG2, format!("{path}\0").as_bytes());
        assert_eq!(p.call("KERNEL32.dll", "SetEnvironmentVariableA", &[ARG, ARG2]), 1);
        assert_eq!(crate::win32::env::get(&p.ctx, "LONGPATH").as_deref(), Some(path.as_str()));
        // The block a child is given: the string after a long one is there.
        let _ = p.memory.write_bytes(NARROW, format!("A={path}\0B=2\0\0").as_bytes());
        let options = super::launch::launch_options(&p.ctx, &mut p.memory, &[0, 0, 0, 0, 0, 0, NARROW, 0, 0, 0], false);
        assert_eq!(options.environment, Some(vec![format!("A={path}"), "B=2".to_string()]));
    });
}

#[test]
fn shell_execute_w_passes_its_parameters_whole() {
    both(|x64| {
        let mut p = Program::new("sew", x64);
        std::fs::create_dir_all(p.root.join("Programy/Żółw")).unwrap();
        std::fs::write(p.root.join("Programy/Żółw/app.exe"), b"MZ").unwrap();
        p.launches();
        p.ctx.shared.borrow_mut().token.elevated = true;
        let (file, parameters) = (p.wide(ARG, "C:\\Programy\\Żółw\\app.exe"), p.wide(ARG2, "\"C:\\Dane\\Zażółć 漢字 🐢.txt\""));
        let value = p.call("SHELL32.dll", "ShellExecuteW", &[0, 0, file, parameters, 0, 1]);
        assert!(value > 32, "ShellExecuteW: {value}");
        assert_eq!(started()[0].1, "\"C:\\Programy\\Żółw\\app.exe\" \"C:\\Dane\\Zażółć 漢字 🐢.txt\"");
    });
}

#[test]
fn the_command_line_is_whole_to_w_readers_and_in_the_code_page_to_a_ones() {
    both(|x64| {
        let mut p = Program::started_with("get", x64, LINE);
        let narrow = unicode::string_to_cp(LINE);
        assert!(narrow.contains(&b'?'), "the code page lacks some of it");
        assert!(narrow.starts_with(b"\"C:\\Programy\\Z\xF3lw\\app.exe\" \"C:\\Dane\\Zaz\xF3lc"), "best fits (#777)");
        // GetCommandLineW / GetCommandLineA.
        let wide = p.call("KERNEL32.dll", "GetCommandLineW", &[]);
        assert_eq!(p.read_wide(wide), LINE);
        let ansi = p.call("KERNEL32.dll", "GetCommandLineA", &[]);
        assert_eq!(p.read_narrow(ansi), narrow);
        // CommandLineToArgvW of it: each argument whole.
        let count = OUT;
        let list = p.call("SHELL32.dll", "CommandLineToArgvW", &[wide, count]);
        let n = p.memory.read_u32(count).unwrap();
        assert_eq!(p.wide_list(list, n), ["C:\\Programy\\Żółw\\app.exe", "C:\\Dane\\Zażółć 漢字 🐢.txt", "/D=C:\\Programy\\Żółw"]);
    });
}

#[test]
fn without_a_whole_line_the_code_page_form_is_read() {
    // Code run without an image (no line kept whole): its narrow line.
    let mut p = Program::new("bare", false);
    let _ = p.memory.write_bytes(NARROW, b"app.exe caf\xe9\0");
    p.ctx.command_line_va = NARROW;
    assert_eq!(crate::win32::command_line_text(&p.ctx, &mut p.memory), "app.exe café");
}
