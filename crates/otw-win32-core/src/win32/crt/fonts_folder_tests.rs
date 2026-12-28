//! C:\WINDOWS\Fonts on a host (#2146): the folder is there and a search
//! of it finds OTW's fonts, as fontconfig (GIMP 3's GTK text) looks for
//! them: GetFileAttributesEx of "C:/WINDOWS/fonts", then `_findfirst` of
//! the folder's entries. 32- and 64-bit programs.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::Sparse, unicode, ApiContext, GuestMemory};

const ARG: u32 = 0x0001_0000;
const OUT: u32 = 0x0002_0000;
const DIRECTORY: u32 = 0x10;

struct Program {
    ctx: ApiContext,
    memory: Sparse,
    x64: bool,
    root: std::path::PathBuf,
}

impl Program {
    fn new(tag: &str, x64: bool) -> Self {
        let root = super::TestDir::drive(&format!("fontsdir-{tag}-{}", if x64 { 64 } else { 32 })).kept();
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        Self { ctx, memory: Sparse::new(if x64 { 8 } else { 4 }), x64, root }
    }

    fn call(&mut self, dll: &str, name: &str, args: &[u32]) -> u32 {
        let import = ImportName::ByName(name.into());
        let args = if self.x64 { Args::new(args.iter().map(|&a| u64::from(a)).collect(), true) } else { Args::narrow(args) };
        SystemCalls::call(&self.ctx, &mut self.memory, dll, &import, &args, 0).unwrap_or_else(|| panic!("{name} not handled")).value
    }

    fn wide(&mut self, va: u32, text: &str) -> u32 {
        unicode::write_wide(&mut self.memory, va, &text.encode_utf16().collect::<Vec<_>>(), true);
        va
    }

    /// The names (and sizes) a W search of `pattern` finds.
    fn find(&mut self, pattern: &str) -> Vec<(String, u32)> {
        let pattern = self.wide(ARG, pattern);
        let handle = self.call("KERNEL32.dll", "FindFirstFileW", &[pattern, OUT]);
        assert_ne!(handle, u32::MAX, "FindFirstFileW: error {}", self.ctx.shared.borrow().last_error);
        let mut found = Vec::new();
        loop {
            let name = String::from_utf16_lossy(&unicode::read_wstr(&mut self.memory, OUT + 44));
            found.push((name, self.memory.read_u32(OUT + 32).unwrap()));
            if self.call("KERNEL32.dll", "FindNextFileW", &[handle, OUT]) == 0 {
                break;
            }
        }
        self.call("KERNEL32.dll", "FindClose", &[handle]);
        found
    }
}

/// The fonts OTW shows: the checkout's `fonts/`.
fn own_set() -> Vec<String> {
    let mut names: Vec<String> = crate::win32::fonts::db().files.iter().filter(|f| f.embedded.is_none()).map(|f| f.guest_name.clone()).collect();
    names.sort();
    names
}

/// Those of them a search for this extension finds.
fn own_set_of(extension: &str) -> Vec<String> {
    own_set().into_iter().filter(|n| n.to_ascii_lowercase().ends_with(extension)).collect()
}

#[test]
fn the_fonts_folder_is_a_folder() {
    for x64 in [false, true] {
        let mut p = Program::new("attrs", x64);
        let path = p.wide(ARG, "C:/WINDOWS/fonts");
        let attributes = p.call("KERNEL32.dll", "GetFileAttributesW", &[path]);
        assert_ne!(attributes, u32::MAX, "there");
        assert_ne!(attributes & DIRECTORY, 0, "a folder");
        // GetFileAttributesExW, as fontconfig's FcStat asks.
        assert_eq!(p.call("KERNEL32.dll", "GetFileAttributesExW", &[path, 0, OUT]), 1);
        assert_ne!(p.memory.read_u32(OUT).unwrap() & DIRECTORY, 0);
        assert!(p.root.join("WINDOWS").join("FONTS").is_dir(), "made on the drive");
    }
}

#[test]
fn a_search_of_the_fonts_folder_finds_otws_fonts() {
    let set = own_set();
    assert!(set.len() >= 40 && set.iter().any(|n| n.eq_ignore_ascii_case("DejaVuSans.ttf")), "{set:?}");
    for x64 in [false, true] {
        let mut p = Program::new("list", x64);
        for extension in [".ttf", ".otf"] {
            let mut names: Vec<String> = p.find(&format!("C:\\WINDOWS\\Fonts\\*{extension}")).into_iter().map(|(n, _)| n).collect();
            names.sort();
            assert_eq!(names, own_set_of(extension));
        }
        // `*` with "." and ".."; another case and '/' alike.
        let all: Vec<String> = p.find("c:/windows/FONTS/*").into_iter().map(|(n, _)| n).collect();
        assert_eq!(&all[..2], [".", ".."]);
        assert_eq!(all.len(), set.len() + 2);
        // A name: that one.
        assert_eq!(p.find("C:\\WINDOWS\\Fonts\\tahoma*").len(), set.iter().filter(|n| n.to_ascii_lowercase().starts_with("tahoma")).count());
    }
}

/// A font of the drive's own in the folder is the one listed, once.
#[test]
fn the_drives_own_file_is_listed_in_place_of_otws() {
    let mut p = Program::new("own", true);
    let folder = p.root.join("WINDOWS").join("FONTS");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("DejaVuSans.ttf"), b"own").unwrap();
    std::fs::write(folder.join("Extra.ttf"), b"extra").unwrap();
    let found = p.find("C:\\WINDOWS\\Fonts\\*.ttf");
    let dejavu: Vec<_> = found.iter().filter(|(n, _)| n.eq_ignore_ascii_case("DejaVuSans.ttf")).collect();
    assert_eq!(dejavu.len(), 1);
    assert_eq!(dejavu[0].1, 3, "the drive's own");
    assert!(found.iter().any(|(n, size)| n == "Extra.ttf" && *size == 5));
    assert_eq!(found.len(), own_set_of(".ttf").len() + 1);
}

/// MinGW's `opendir`, as fontconfig lists the folder: the UCRT's
/// `_findfirst64i32` finds the fonts.
#[test]
fn findfirst_lists_the_fonts_folder() {
    for x64 in [false, true] {
        let mut p = Program::new("findfirst", x64);
        let _ = p.memory.write_bytes(ARG, b"C:/WINDOWS/fonts/*\0");
        let handle = p.call("api-ms-win-crt-filesystem-l1-1-0.dll", "_findfirst64i32", &[ARG, OUT]);
        assert_ne!(handle, u32::MAX);
        let mut count = 1;
        while p.call("api-ms-win-crt-filesystem-l1-1-0.dll", "_findnext64i32", &[handle, OUT]) == 0 {
            count += 1;
        }
        assert_eq!(count, own_set().len() + 2, "the fonts, \".\" and \"..\"");
    }
}

#[test]
fn which_paths_are_the_fonts_folder() {
    use super::fonts_folder::in_or_is_fonts_folder as is;
    for path in ["C:\\WINDOWS\\Fonts", "c:/windows/fonts", "C:\\WINDOWS\\FONTS\\", "\\\\?\\C:\\Windows\\Fonts\\a.ttf"] {
        assert!(is(path.as_bytes()), "{path}");
    }
    for path in ["C:\\WINDOWS\\FontsX", "C:\\WINDOWS", "D:\\WINDOWS\\Fonts"] {
        assert!(!is(path.as_bytes()), "{path}");
    }
}
