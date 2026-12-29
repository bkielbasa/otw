//! The PathCch functions that change a path in place, against what
//! Windows does (#2896), for both widths, a 64-bit program's paths above
//! 4 GiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::{High, Sparse}, unicode, ApiContext, GuestMemory, GuestMemoryAt};

const DLL: &str = "api-ms-win-core-path-l1-1-0.dll";
const HEAP: u64 = 0x8_0000_0000;

/// A program of one width with its path, extension and outs.
struct Program<M: GuestMemory> {
    ctx: ApiContext,
    memory: M,
    is64: bool,
    base: u64,
}

impl<M: GuestMemory> Program<M> {
    fn new(memory: M, base: u64) -> Self {
        let ctx = ApiContext::default();
        let is64 = memory.ptr_size() == 8;
        ctx.shared.borrow_mut().x64 = is64;
        Self { ctx, memory, is64, base }
    }

    fn put(&mut self, at: u64, text: &str) -> u64 {
        unicode::write_wide_at(&mut self.memory, at, &text.encode_utf16().collect::<Vec<_>>(), true);
        at
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u32 {
        let name = ImportName::ByName(name.into());
        let count = SystemCalls::arg_count(&self.ctx, DLL, &name);
        assert!(self.is64 || count == Some(args.len()), "{name:?} removes {count:?} slots");
        let outcome = SystemCalls::call(&self.ctx, &mut self.memory, DLL, &name, &Args::new(args.to_vec(), self.is64), 0);
        outcome.unwrap_or_else(|| panic!("{name:?} not handled")).value
    }

    fn pointer(&mut self, at: u64) -> u64 {
        let size = if self.is64 { 8 } else { 4 };
        let mut bytes = self.memory.read_bytes_at(at, size).unwrap();
        bytes.resize(8, 0);
        u64::from_le_bytes(bytes.try_into().unwrap())
    }

    fn text(&mut self, at: u64) -> String {
        String::from_utf16_lossy(&unicode::read_wstr_at(&mut self.memory, at))
    }

    /// One call of the probe, as the line it prints for it (without a
    /// long path's abbreviation).
    fn line(&mut self, name: &str, path: &str, extension: Option<Option<&str>>, size: u64) -> String {
        let (buffer, more, outs) = (self.base, self.base + 0x2000, self.base + 0x3000);
        self.put(buffer, path);
        let _ = self.memory.write_bytes_at(outs, &[0x5A; 16]);
        let place = |at: u64| if at == 0 { "null".to_owned() } else { ((at - buffer) / 2).to_string() };
        let mut line = format!("{name} \"{path}\"");
        match extension {
            Some(text) => {
                let at = text.map_or(0, |text| self.put(more, text));
                line += &text.map_or(" +null".to_owned(), |text| format!(" +\"{text}\""));
                let hr = self.call(name, &[buffer, size, at]);
                line + &format!(" {size} {hr:08x} \"{}\"", self.text(buffer))
            }
            None if name == "PathCchFindExtension" => {
                let hr = self.call(name, &[buffer, size, outs]);
                line + &format!(" {size} {hr:08x} {}", place(self.pointer(outs)))
            }
            None if name.ends_with("Ex") => {
                let hr = self.call(name, &[buffer, size, outs, outs + 8]);
                let (end, left) = (place(self.pointer(outs)), self.pointer(outs + 8));
                line + &format!(" {size} {hr:08x} \"{}\" {end} {left}", self.text(buffer))
            }
            None => {
                let hr = self.call(name, &[buffer, size]);
                line + &format!(" {size} {hr:08x} \"{}\"", self.text(buffer))
            }
        }
    }
}

/// Makes each kept call in `program`.
fn replay<M: GuestMemory>(program: &mut Program<M>) {
    let kept: Vec<&str> = include_str!("testdata/pathcch2896-windows.txt").lines().filter(|line| !line.starts_with('#')).collect();
    assert!(kept.len() > 100);
    for line in kept {
        // FUNCTION "path" [+"extension" or +null] units ...
        let (name, rest) = line.split_once(" \"").unwrap();
        let (path, rest) = rest.split_once('"').unwrap();
        let (extension, rest) = match rest.strip_prefix(" +") {
            Some(rest) if rest.starts_with("null") => (Some(None), &rest[4..]),
            Some(rest) => {
                let (text, rest) = rest[1..].split_once('"').unwrap();
                (Some(Some(text)), rest)
            }
            None => (None, rest),
        };
        let size = rest.split_whitespace().next().unwrap().parse().unwrap();
        assert_eq!(program.line(name, path, extension, size), line, "64-bit {}", program.is64);
    }
}

#[test]
fn a_64_bit_programs_calls_answer_as_on_windows() {
    let mut program = Program::new(High::new(), HEAP);
    replay(&mut program);
    let low = &program.memory.low.memory.0;
    assert!((0..0x1_0000u32).all(|at| !low.contains_key(&at)), "written at the low halves");
}

#[test]
fn a_32_bit_programs_calls_answer_as_on_windows() {
    replay(&mut Program::new(Sparse::new(4), 0x10_0000));
}

#[test]
fn a_path_is_changed_up_to_259_characters_and_an_extension_up_to_255() {
    // Lengths of the same run (its lines shorten long paths): the path's,
    // the extension's, the HRESULT and the length after.
    let mut program = Program::new(High::new(), HEAP);
    let base = program.base;
    let p = |n: usize| "p".repeat(n);
    for (name, path, extension, hr, after) in [
        ("PathCchAddExtension", 257, 1, 0, 259),
        ("PathCchAddExtension", 258, 1, 0x8007_00CE, 258),
        ("PathCchAddExtension", 259, 0, 0, 259),
        ("PathCchAddExtension", 260, 0, 0x8007_0057, 260),
        ("PathCchAddExtension", 1, 255, 0, 257),
        ("PathCchAddExtension", 1, 256, 0x8007_0057, 1),
        ("PathCchRenameExtension", 257, 1, 0, 259),
        ("PathCchRenameExtension", 258, 1, 0x8007_00CE, 259),
        ("PathCchRenameExtension", 260, 1, 0x8007_0057, 260),
    ] {
        program.put(base, &p(path));
        let more = program.put(base + 0x2000, &format!(".{}", "e".repeat(extension)));
        assert_eq!(program.call(name, &[base, 600, more]), hr, "{name} {path} {extension}");
        assert_eq!(program.text(base).len(), after, "{name} {path} {extension}");
    }
    // Finding one and the backslashes take a longer path.
    for (length, removed) in [(259, 0), (260, 0x8007_0057), (300, 0x8007_0057)] {
        let path = format!("{}.p", p(length - 2));
        program.put(base, &path);
        assert_eq!(program.call("PathCchFindExtension", &[base, 600, base + 0x3000]), 0);
        assert_eq!(program.pointer(base + 0x3000), base + 2 * (length as u64 - 2));
        assert_eq!(program.call("PathCchRemoveExtension", &[base, 600]), removed, "{length}");
    }
    program.put(base, &p(261));
    assert_eq!(program.call("PathCchAddBackslashEx", &[base, 600, 0, 0]), 0);
    assert_eq!(program.text(base).len(), 262);
}
