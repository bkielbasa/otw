//! Tests of Unicode paths end to end (#706), for 32- and 64-bit programs.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::Sparse, unicode, ApiContext, GuestMemory};

const TURTLE: &str = "Żółw ąę 🐢 漢字.txt";
const ARG: u32 = 0x0001_0000;
const ARG2: u32 = 0x0001_4000;
const OUT: u32 = 0x0002_0000;

/// A program of either width, with a drive C: of its own.
struct Program {
    ctx: ApiContext,
    memory: Sparse,
    x64: bool,
    root: std::path::PathBuf,
}

impl Program {
    fn new(tag: &str, x64: bool) -> Self {
        let root = super::TestDir::drive(&format!("unipath-{tag}-{}", if x64 { 64 } else { 32 })).kept();
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        Self { ctx, memory: Sparse::new(if x64 { 8 } else { 4 }), x64, root }
    }

    /// The program's call of `name`, as its import makes it.
    fn call(&mut self, dll: &str, name: &str, args: &[u32]) -> u32 {
        let import = ImportName::ByName(name.into());
        let args = if self.x64 { Args::new(args.iter().map(|&a| u64::from(a)).collect(), true) } else { Args::narrow(args) };
        SystemCalls::call(&self.ctx, &mut self.memory, dll, &import, &args, 0).unwrap_or_else(|| panic!("{name} not handled")).value
    }

    fn kernel32(&mut self, name: &str, args: &[u32]) -> u32 {
        self.call("KERNEL32.dll", name, args)
    }

    fn wide(&mut self, va: u32, text: &str) -> u32 {
        unicode::write_wide(&mut self.memory, va, &text.encode_utf16().collect::<Vec<_>>(), true);
        va
    }

    fn ansi(&mut self, va: u32, bytes: &[u8]) -> u32 {
        let _ = self.memory.write_bytes(va, &[bytes, &[0]].concat());
        va
    }

    fn read_wide(&mut self, va: u32) -> String {
        String::from_utf16_lossy(&unicode::read_wstr(&mut self.memory, va))
    }

    fn error(&self) -> u32 {
        self.ctx.shared.borrow().last_error
    }

    /// The names a W search of `pattern` finds.
    fn find_wide(&mut self, pattern: &str) -> Vec<String> {
        let pattern = self.wide(ARG, pattern);
        let handle = self.kernel32("FindFirstFileW", &[pattern, OUT]);
        assert_ne!(handle, u32::MAX, "FindFirstFileW: error {}", self.error());
        let mut names = vec![self.read_wide(OUT + 44)];
        while self.kernel32("FindNextFileW", &[handle, OUT]) != 0 {
            names.push(self.read_wide(OUT + 44));
        }
        self.kernel32("FindClose", &[handle]);
        names
    }

    /// The names an A search of `pattern` finds (code-page bytes).
    fn find_ansi(&mut self, pattern: &[u8]) -> Vec<Vec<u8>> {
        let pattern = self.ansi(ARG, pattern);
        let handle = self.kernel32("FindFirstFileA", &[pattern, OUT]);
        assert_ne!(handle, u32::MAX, "FindFirstFileA: error {}", self.error());
        let mut names = vec![crate::win32::read_cstr(&mut self.memory, OUT + 44)];
        while self.kernel32("FindNextFileA", &[handle, OUT]) != 0 {
            names.push(crate::win32::read_cstr(&mut self.memory, OUT + 44));
        }
        self.kernel32("FindClose", &[handle]);
        names
    }
}

fn both(test: impl Fn(Program)) {
    for x64 in [false, true] {
        test(Program::new("t", x64));
    }
}

#[test]
fn a_w_program_makes_lists_renames_copies_and_deletes_files_with_any_name() {
    both(|mut p| {
        std::fs::create_dir_all(p.root.join("UNI")).unwrap();
        // CreateFileW: the file has its name whole on the disk.
        let path = p.wide(ARG, &format!("C:\\UNI\\{TURTLE}"));
        let file = p.kernel32("CreateFileW", &[path, 0x4000_0000, 0, 0, 2, 0x80, 0]);
        assert_ne!(file, u32::MAX, "CreateFileW: error {}", p.error());
        p.kernel32("CloseHandle", &[file]);
        assert!(p.root.join("UNI").join(TURTLE).is_file(), "{:?}", std::fs::read_dir(p.root.join("UNI")).unwrap().map(|e| e.unwrap().file_name()).collect::<Vec<_>>());
        // Opened again in another case of its letters, as Windows does.
        let upper = p.wide(ARG, &format!("C:\\UNI\\{}", TURTLE.to_uppercase()));
        let again = p.kernel32("CreateFileW", &[upper, 0x8000_0000, 1, 0, 3, 0x80, 0]);
        assert_ne!(again, u32::MAX, "opened by its capitals: error {}", p.error());
        p.kernel32("CloseHandle", &[again]);
        // FindFirstFileW lists it whole; a pattern with its letters finds it.
        assert_eq!(p.find_wide("C:\\UNI\\*.txt"), vec![TURTLE.to_string()]);
        assert_eq!(p.find_wide("C:\\UNI\\?ółw*"), vec![TURTLE.to_string()], "'?' is a character");
        assert_eq!(p.find_wide("C:\\UNI\\ŻÓŁW*"), vec![TURTLE.to_string()], "in any case");
        let path = p.wide(ARG, &format!("C:\\UNI\\{TURTLE}"));
        assert_eq!(p.kernel32("GetFileAttributesW", &[path]), 0x20);
        // MoveFileW, CopyFileW, DeleteFileW.
        let (from, to) = (p.wide(ARG, &format!("C:\\UNI\\{TURTLE}")), p.wide(ARG2, "C:\\UNI\\Zażółć.txt"));
        assert_eq!(p.kernel32("MoveFileW", &[from, to]), 1, "error {}", p.error());
        assert!(p.root.join("UNI/Zażółć.txt").is_file());
        let (from, to) = (p.wide(ARG, "C:\\UNI\\Zażółć.txt"), p.wide(ARG2, "C:\\UNI\\コピー.txt"));
        assert_eq!(p.kernel32("CopyFileW", &[from, to, 1]), 1, "error {}", p.error());
        assert!(p.root.join("UNI/コピー.txt").is_file());
        let gone = p.wide(ARG, "C:\\UNI\\Zażółć.txt");
        assert_eq!(p.kernel32("DeleteFileW", &[gone]), 1);
        assert!(!p.root.join("UNI/Zażółć.txt").exists());
        // CreateDirectoryW, SetCurrentDirectoryW, GetCurrentDirectoryW:
        // the length in UTF-16 units, as Windows counts it.
        let folder = p.wide(ARG, "C:\\UNI\\Katalog Łódź");
        assert_eq!(p.kernel32("CreateDirectoryW", &[folder, 0]), 1);
        assert!(p.root.join("UNI/Katalog Łódź").is_dir());
        assert_eq!(p.kernel32("SetCurrentDirectoryW", &[folder]), 1, "error {}", p.error());
        let length = p.kernel32("GetCurrentDirectoryW", &[260, OUT]);
        assert_eq!(p.read_wide(OUT), "C:\\UNI\\Katalog Łódź");
        assert_eq!(length, "C:\\UNI\\Katalog Łódź".encode_utf16().count() as u32);
        assert_eq!(p.kernel32("GetCurrentDirectoryW", &[5, OUT]), length + 1, "too small: the room it needs");
        // GetFullPathNameW of a relative name: whole, its file part.
        let name = p.wide(ARG, "żółw.txt");
        let length = p.kernel32("GetFullPathNameW", &[name, 260, OUT, OUT + 0x1000]);
        assert_eq!(p.read_wide(OUT), "C:\\UNI\\Katalog Łódź\\żółw.txt");
        assert_eq!(length, 28);
        let part = p.memory.read_u32(OUT + 0x1000).unwrap();
        assert_eq!(p.read_wide(part), "żółw.txt");
        // GetTempFileNameW in it.
        let (dir, prefix) = (p.wide(ARG, "C:\\UNI\\Katalog Łódź"), p.wide(ARG2, "żół"));
        assert_eq!(p.kernel32("GetTempFileNameW", &[dir, prefix, 0x1234, OUT]), 0x1234);
        assert_eq!(p.read_wide(OUT), "C:\\UNI\\Katalog Łódź\\żół1234.TMP");
        let root = p.wide(ARG, "C:\\");
        assert_eq!(p.kernel32("SetCurrentDirectoryW", &[root]), 1);
        let folder = p.wide(ARG, "C:\\UNI\\Katalog Łódź");
        assert_eq!(p.kernel32("RemoveDirectoryW", &[folder]), 1);
        assert!(!p.root.join("UNI/Katalog Łódź").exists());
        // LoadLibraryW finds a DLL by its Unicode name (this one is no
        // DLL: ERROR_BAD_EXE_FORMAT, not ERROR_MOD_NOT_FOUND).
        std::fs::write(p.root.join("UNI/Żółw 🐢.dll"), b"not a program").unwrap();
        let dll = p.wide(ARG, "C:\\UNI\\Żółw 🐢.dll");
        assert_eq!(p.kernel32("LoadLibraryW", &[dll]), 0);
        assert_eq!(p.error(), 193, "found by its name");
    });
}

/// IDLIST.EXE and IDLIST32.EXE's `unicode_files` (idlist.c until #1048,
/// #706) step by step, without the programs: a file named in Polish, a
/// folder in Polish and Japanese made the current one, a file named
/// with an emoji written relative to it, found by pattern, sized,
/// renamed to a Japanese name, copied back, read by its name in other
/// capitals, a DLL named with an emoji found by LoadLibraryExW, the
/// folder's name to an A caller, and all of it deleted.
#[test]
fn idlist_guest_unicode_files_steps() {
    const ZOLW: &str = "Żółw ąę.txt";
    const UNI_DIR: &str = "C:\\OTW\\IDLTEST\\Zażółć 漢字";
    const UNI_FILE: &str = "gęślą 🐢.txt";
    const UNI_MOVED: &str = "コピー.txt";
    const DLL: &str = "🐢 żółw.dll";
    const TEXT: &[u8] = "Zażółć".as_bytes();
    both(|mut p| {
        std::fs::create_dir_all(p.root.join("OTW/IDLTEST")).unwrap();
        let write_file = |p: &mut Program, path: &str, text: &[u8]| {
            let path = p.wide(ARG, path);
            let file = p.kernel32("CreateFileW", &[path, 0x4000_0000, 0, 0, 2, 0x80, 0]);
            assert_ne!(file, u32::MAX, "CreateFileW: error {}", p.error());
            let _ = p.memory.write_bytes(ARG2, text);
            assert_eq!(p.kernel32("WriteFile", &[file, ARG2, text.len() as u32, OUT, 0]), 1);
            assert_eq!(p.memory.read_u32(OUT), Some(text.len() as u32));
            p.kernel32("CloseHandle", &[file]);
        };
        let attributes = |p: &mut Program, path: &str| {
            let path = p.wide(ARG, path);
            p.kernel32("GetFileAttributesW", &[path])
        };
        write_file(&mut p, &format!("C:\\OTW\\IDLTEST\\{ZOLW}"), b"x");
        assert!(p.find_wide("C:\\OTW\\IDLTEST\\*").contains(&ZOLW.to_string()), "FindFirstFileW lists it whole");
        let folder = p.wide(ARG, UNI_DIR);
        assert_eq!(p.kernel32("CreateDirectoryW", &[folder, 0]), 1);
        assert_eq!(attributes(&mut p, UNI_DIR), 0x10, "GetFileAttributesW of the folder");
        let folder = p.wide(ARG, UNI_DIR);
        assert_eq!(p.kernel32("SetCurrentDirectoryW", &[folder]), 1);
        let length = p.kernel32("GetCurrentDirectoryW", &[260, OUT]);
        assert_eq!((p.read_wide(OUT).as_str(), length), (UNI_DIR, UNI_DIR.encode_utf16().count() as u32));
        // An emoji's name, relative to the folder.
        write_file(&mut p, UNI_FILE, TEXT);
        let name = p.wide(ARG, UNI_FILE);
        let length = p.kernel32("GetFullPathNameW", &[name, 260, OUT, OUT + 0x1000]);
        let whole = format!("{UNI_DIR}\\{UNI_FILE}");
        assert_eq!((p.read_wide(OUT), length), (whole.clone(), whole.encode_utf16().count() as u32));
        let part = p.memory.read_u32(OUT + 0x1000).unwrap();
        assert_eq!(p.read_wide(part), UNI_FILE);
        assert!(p.find_wide(&format!("{UNI_DIR}\\*.txt")).contains(&UNI_FILE.to_string()));
        assert!(p.find_wide("?ę*").contains(&UNI_FILE.to_string()), "'?' in a pattern is one character");
        let name = p.wide(ARG, UNI_FILE);
        assert_eq!(p.kernel32("GetFileAttributesExW", &[name, 0, OUT]), 1);
        assert_eq!(p.memory.read_u32(OUT + 32), Some(10), "GetFileAttributesExW: its size");
        // MoveFileW to a Japanese name, CopyFileW back.
        let (from, to) = (p.wide(ARG, UNI_FILE), p.wide(ARG2, UNI_MOVED));
        assert_eq!(p.kernel32("MoveFileW", &[from, to]), 1, "error {}", p.error());
        assert_eq!(attributes(&mut p, UNI_FILE), u32::MAX);
        assert_ne!(attributes(&mut p, UNI_MOVED), u32::MAX, "it is there by its new name only");
        let (from, to) = (p.wide(ARG, UNI_MOVED), p.wide(ARG2, UNI_FILE));
        assert_eq!(p.kernel32("CopyFileW", &[from, to, 1]), 1, "error {}", p.error());
        // Read back by its name in other capitals.
        let upper = p.wide(ARG, "コピー.TXT");
        let file = p.kernel32("CreateFileW", &[upper, 0x8000_0000, 1, 0, 3, 0, 0]);
        assert_ne!(file, u32::MAX, "error {}", p.error());
        assert_eq!(p.kernel32("ReadFile", &[file, OUT, 31, OUT + 0x100, 0]), 1);
        assert_eq!(p.memory.read_u32(OUT + 0x100), Some(10));
        assert_eq!(p.memory.read_bytes(OUT, 10).unwrap(), TEXT, "CreateFileW reads it back");
        p.kernel32("CloseHandle", &[file]);
        // A DLL named with an emoji is found by its name (this one is
        // no program: ERROR_BAD_EXE_FORMAT, not ERROR_MOD_NOT_FOUND).
        std::fs::write(p.root.join("OTW/IDLTEST/Zażółć 漢字").join(DLL), b"not a program").unwrap();
        let dll = p.wide(ARG, DLL);
        assert_eq!(p.kernel32("LoadLibraryExW", &[dll, 0, 2]), 0);
        assert_eq!(p.error(), 193, "LoadLibraryExW finds a DLL named with an emoji");
        // An A caller: '?' for what the code page lacks.
        assert!(p.kernel32("GetCurrentDirectoryA", &[260, OUT]) > 0);
        assert_eq!(crate::win32::read_cstr(&mut p.memory, OUT), b"C:\\OTW\\IDLTEST\\Zaz\xF3lc ??");
        for name in [UNI_FILE, UNI_MOVED, DLL] {
            let name = p.wide(ARG, name);
            assert_eq!(p.kernel32("DeleteFileW", &[name]), 1, "DeleteFileW: error {}", p.error());
        }
        let out = p.wide(ARG, "C:\\OTW");
        assert_eq!(p.kernel32("SetCurrentDirectoryW", &[out]), 1);
        let folder = p.wide(ARG, UNI_DIR);
        assert_eq!(p.kernel32("RemoveDirectoryW", &[folder]), 1, "error {}", p.error());
        assert_eq!(attributes(&mut p, UNI_DIR), u32::MAX, "the folder is gone");
    });
}

#[test]
fn an_a_program_gives_and_gets_paths_in_its_code_page() {
    both(|mut p| {
        std::fs::create_dir_all(p.root.join("UNI")).unwrap();
        std::fs::write(p.root.join("UNI").join("Żółw.txt"), b"x").unwrap();
        // "café" in Windows-1252: é is 0xE9, the file's name is "café".
        let path = p.ansi(ARG, b"C:\\UNI\\caf\xe9.txt");
        let file = p.kernel32("CreateFileA", &[path, 0x4000_0000, 0, 0, 2, 0x80, 0]);
        assert_ne!(file, u32::MAX, "CreateFileA: error {}", p.error());
        p.kernel32("CloseHandle", &[file]);
        assert!(p.root.join("UNI/café.txt").is_file());
        // FindFirstFileA: names in the code page, a best fit or '?' for
        // what it lacks (#707): Żółw as Zólw.
        let mut names = p.find_ansi(b"C:\\UNI\\*.txt");
        names.sort();
        assert_eq!(names, vec![b"Z\xf3lw.txt".to_vec(), b"caf\xe9.txt".to_vec()]);
        // GetCurrentDirectoryA and GetFullPathNameA in a folder named
        // in the code page.
        std::fs::create_dir_all(p.root.join("UNI/Füße")).unwrap();
        let folder = p.ansi(ARG, b"C:\\UNI\\F\xfc\xdfe");
        assert_eq!(p.kernel32("SetCurrentDirectoryA", &[folder]), 1, "error {}", p.error());
        assert_eq!(p.kernel32("GetCurrentDirectoryA", &[260, OUT]), 11);
        assert_eq!(crate::win32::read_cstr(&mut p.memory, OUT), b"C:\\UNI\\F\xfc\xdfe");
        let name = p.ansi(ARG, b"\xe9t\xe9.txt");
        assert_eq!(p.kernel32("GetFullPathNameA", &[name, 260, OUT, 0]), 19);
        assert_eq!(crate::win32::read_cstr(&mut p.memory, OUT), b"C:\\UNI\\F\xfc\xdfe\\\xe9t\xe9.txt");
        // A W program in the same folder sees it whole.
        assert_eq!(p.kernel32("GetCurrentDirectoryW", &[260, OUT]), 11);
        assert_eq!(p.read_wide(OUT), "C:\\UNI\\Füße");
    });
}

#[test]
fn module_file_names_are_whole_to_w_callers_and_in_the_code_page_to_a_ones() {
    both(|mut p| {
        p.ctx.shared.borrow_mut().program_path = "C:\\Programy\\Żółw\\app.exe".as_bytes().to_vec();
        assert_eq!(p.kernel32("GetModuleFileNameW", &[0, OUT, 260]), 24);
        assert_eq!(p.read_wide(OUT), "C:\\Programy\\Żółw\\app.exe");
        // Cut to the buffer, NUL included, and ERROR_INSUFFICIENT_BUFFER.
        assert_eq!(p.kernel32("GetModuleFileNameW", &[0, OUT, 5]), 5);
        assert_eq!(p.read_wide(OUT), "C:\\P");
        assert_eq!(p.error(), 122);
        assert_eq!(p.kernel32("GetModuleFileNameA", &[0, OUT, 260]), 24);
        assert_eq!(crate::win32::read_cstr(&mut p.memory, OUT), b"C:\\Programy\\Z\xf3lw\\app.exe");
    });
}

#[test]
fn otw_s_own_calls_give_a_functions_paths_in_utf8() {
    // The shell, a W function: what they hand an A function is UTF-8,
    // whole; a call of the program's made meanwhile (a call back into
    // it) is in the code page again, and after it OTW's is UTF-8 still.
    let p = Program::new("own", false);
    let mut memory = Sparse::new(4);
    let _ = memory.write_bytes(ARG, &[TURTLE.as_bytes(), &[0]].concat());
    assert!(!super::paths_utf8(&p.ctx, &memory), "a call of no one's: the program's");
    {
        let _own = super::PathText::utf8(&p.ctx, memory.current_thread());
        assert_eq!(super::read_path(&p.ctx, &mut memory, ARG), TURTLE.as_bytes());
        assert_eq!(super::path_out(&p.ctx, &memory, TURTLE.as_bytes()), TURTLE.as_bytes());
        {
            let _program = super::PathText::code_page(&p.ctx, memory.current_thread());
            // (Each half of a surrogate pair a '?', as WideCharToMultiByte gives it.)
            assert_eq!(super::path_out(&p.ctx, &memory, "é🐢".as_bytes()), b"\xe9??");
            assert_eq!(super::path_in(&p.ctx, &memory, b"\xe9".to_vec()), "é".as_bytes());
        }
        assert!(super::paths_utf8(&p.ctx, &memory));
    }
    assert!(!super::paths_utf8(&p.ctx, &memory));
    // CreateFileA called by OTW (dispatch_with_memory) with UTF-8.
    let file = crate::win32::dispatch_with_memory(&p.ctx, &mut memory, "KERNEL32.dll", &ImportName::ByName("CreateFileA".into()), &[ARG, 0x4000_0000, 0, 0, 2, 0x80, 0], 0).unwrap().value;
    assert_ne!(file, u32::MAX);
    assert!(p.root.join(TURTLE).is_file());
}

/// The program runs as "Łukasz Żółw", whose folder Windows-1252 cannot
/// say all of.
fn polish_user(p: &Program) {
    use crate::win32::security::{Sid, Token};
    p.ctx.shared.borrow_mut().token = Token::user("Łukasz Żółw", Sid::new(5, &[21, 1, 2, 3, 1000]), false, "C:\\Users\\Łukasz Żółw", false);
}

fn narrow_at(p: &mut Program, va: u32) -> Vec<u8> {
    crate::win32::read_cstr(&mut p.memory, va)
}

/// #783: the A environment functions give a value in the code page
/// with best fits, its length in its bytes, and read a program's names
/// and values through the code page, as Windows does.
#[test]
fn the_a_environment_functions_go_through_the_code_page() {
    both(|mut p| {
        polish_user(&p);
        let name = p.ansi(ARG, b"USERPROFILE");
        assert_eq!(p.kernel32("GetEnvironmentVariableA", &[name, OUT, 260]), 20);
        assert_eq!(narrow_at(&mut p, OUT), b"C:\\Users\\Lukasz Z\xF3lw");
        assert_eq!(p.kernel32("GetEnvironmentVariableA", &[name, OUT, 20]), 21, "too small: the room needed");
        let wide_name = p.wide(ARG2, "USERPROFILE");
        assert_eq!(p.kernel32("GetEnvironmentVariableW", &[wide_name, OUT, 260]), 20);
        assert_eq!(p.read_wide(OUT), "C:\\Users\\Łukasz Żółw", "the W function's whole");
        // A name and a value in Windows-1252: XÉ=café.
        let (name, value) = (p.ansi(ARG, b"X\xC9"), p.ansi(ARG2, b"caf\xE9"));
        assert_eq!(p.kernel32("SetEnvironmentVariableA", &[name, value]), 1);
        let wide_name = p.wide(ARG2 + 0x100, "XÉ");
        assert_eq!(p.kernel32("GetEnvironmentVariableW", &[wide_name, OUT, 260]), 4);
        assert_eq!(p.read_wide(OUT), "café");
        assert_eq!(p.kernel32("GetEnvironmentVariableA", &[name, OUT, 260]), 4, "the A name found");
        assert_eq!(narrow_at(&mut p, OUT), b"caf\xE9");
        // ExpandEnvironmentStringsA: its source from the code page, the
        // text back in it (the length with the NUL).
        let source = p.ansi(ARG, b"%X\xC9%\\%USERPROFILE%");
        assert_eq!(p.kernel32("ExpandEnvironmentStringsA", &[source, OUT, 260]), 26);
        assert_eq!(narrow_at(&mut p, OUT), b"caf\xE9\\C:\\Users\\Lukasz Z\xF3lw");
        // GetEnvironmentStringsA's block too.
        let block = p.kernel32("GetEnvironmentStringsA", &[]);
        let bytes = p.memory.read_bytes(block, 4096).unwrap();
        assert!(bytes.windows(32).any(|w| w == b"USERPROFILE=C:\\Users\\Lukasz Z\xF3lw"), "{bytes:?}");
    });
}

/// #783: the C library's getenv gives the code page's form of a value
/// (best fits), `_wgetenv` the value whole; a narrow name is in the
/// code page.
#[test]
fn getenv_gives_the_code_page_and_wgetenv_the_whole_value() {
    both(|mut p| {
        polish_user(&p);
        let dll = if p.x64 { "ucrtbase.dll" } else { "msvcrt.dll" };
        let name = p.ansi(ARG, b"USERPROFILE");
        let value = p.call(dll, "getenv", &[name]);
        assert_eq!(narrow_at(&mut p, value), b"C:\\Users\\Lukasz Z\xF3lw");
        let wide_name = p.wide(ARG2, "USERPROFILE");
        let value = p.call(dll, "_wgetenv", &[wide_name]);
        assert_eq!(p.read_wide(value), "C:\\Users\\Łukasz Żółw");
        // (Set through the runtime: what SetEnvironmentVariable sets
        // after the runtime has its list, `getenv` does not see, #2329.)
        let (name, both) = (p.ansi(ARG, b"X\xC9"), p.ansi(ARG2, b"X\xC9=caf\xE9"));
        assert_eq!(p.call(dll, "_putenv", &[both]), 0);
        let value = p.call(dll, "getenv", &[name]);
        assert_eq!(narrow_at(&mut p, value), b"caf\xE9");
    });
}

/// #782: SPI_SETDESKWALLPAPER and SPI_GETDESKWALLPAPER give a W
/// caller the picture's path whole, an A caller its code-page form.
#[test]
fn a_w_caller_sets_and_reads_a_wallpaper_path_whole() {
    both(|mut p| {
        std::fs::create_dir_all(p.root.join("Tapety")).unwrap();
        let picture = std::fs::read(std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("binaries/test-images/base420.jpg")).unwrap();
        std::fs::write(p.root.join("Tapety").join("Żółw.jpg"), picture).unwrap();
        let path = p.wide(ARG, "C:\\Tapety\\Żółw.jpg");
        assert_eq!(p.call("USER32.dll", "SystemParametersInfoW", &[0x14, 0, path, 0]), 1, "SPI_SETDESKWALLPAPER");
        assert_eq!(p.call("USER32.dll", "SystemParametersInfoW", &[0x73, 260, OUT, 0]), 1, "SPI_GETDESKWALLPAPER");
        assert_eq!(p.read_wide(OUT), "C:\\Tapety\\Żółw.jpg");
        assert_eq!(p.call("USER32.dll", "SystemParametersInfoW", &[0x73, 5, OUT, 0]), 1);
        assert_eq!(p.read_wide(OUT), "C:\\T", "what fits");
        assert_eq!(p.call("USER32.dll", "SystemParametersInfoA", &[0x73, 260, OUT, 0]), 1);
        assert_eq!(narrow_at(&mut p, OUT), b"C:\\Tapety\\Z\xF3lw.jpg");
    });
}

#[test]
fn the_c_library_s_wide_functions_take_any_name_and_narrow_ones_the_code_page() {
    both(|mut p| {
        let dll = if p.x64 { "ucrtbase.dll" } else { "msvcrt.dll" };
        // _wfopen makes the file by its name whole; _wstat finds it.
        let (path, mode) = (p.wide(ARG, &format!("C:\\{TURTLE}")), p.wide(ARG2, "w"));
        let stream = p.call(dll, "_wfopen", &[path, mode]);
        assert_ne!(stream, 0, "_wfopen");
        p.call(dll, "fclose", &[stream]);
        assert!(p.root.join(TURTLE).is_file());
        // fopen's narrow path is in the code page.
        let (path, mode) = (p.ansi(ARG, b"C:\\na\xefve.txt"), p.ansi(ARG2, b"w"));
        let stream = p.call(dll, "fopen", &[path, mode]);
        assert_ne!(stream, 0, "fopen");
        p.call(dll, "fclose", &[stream]);
        assert!(p.root.join("naïve.txt").is_file());
    });
}

#[test]
fn wsprintfw_makes_a_path_of_any_characters() {
    // A program building a path with wsprintfW (IDLIST, #706): the
    // emoji and the Japanese came out as '?'.
    both(|mut p| {
        let (format, folder, name) = (p.wide(ARG, "%s\\%s|%-4s|%.2s|%c%S"), p.wide(ARG2, "C:\\Zażółć 漢字"), p.wide(ARG2 + 0x100, "gęś 🐢.txt"));
        let (short, narrow) = (p.wide(ARG2 + 0x200, "ż"), p.ansi(ARG2 + 0x300, b"caf\xe9"));
        // (The words the call reads: the buffer, the format and 16 values.)
        let mut args = vec![OUT, format, folder, name, short, name, 0x0142, narrow, 0];
        args.resize(2 + crate::win32::controls::WSPRINTF_VALUES, 0);
        let length = p.call("USER32.dll", "wsprintfW", &args);
        let expected = "C:\\Zażółć 漢字\\gęś 🐢.txt|ż   |gę|łcafé";
        assert_eq!(p.read_wide(OUT), expected);
        assert_eq!(length, expected.encode_utf16().count() as u32);
    });
}

#[test]
fn names_match_in_any_case_of_any_letter() {
    use crate::win32::kernel32::wildcard_match;
    assert!(otw_fs::filesystem::same_name("ŻÓŁW.TXT", "żółw.txt"));
    assert!(otw_fs::filesystem::same_name("ПРИВЕТ", "привет"));
    assert!(!otw_fs::filesystem::same_name("żółw", "zolw"));
    assert!(wildcard_match("*.TXT".as_bytes(), "Żółw.txt".as_bytes()));
    assert!(wildcard_match("?ÓŁW.*".as_bytes(), "żółw.txt".as_bytes()));
    assert!(wildcard_match("🐢?".as_bytes(), "🐢x".as_bytes()), "a character beyond the BMP is one character");
    assert!(!wildcard_match("??ółw.txt".as_bytes(), "żółw.txt".as_bytes()));
}
