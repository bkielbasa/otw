//! `scripts/windows-oracle/cc2263.c` (#2263, #2241) replayed: its cases run
//! through a program's own imports, in a 32-bit program and a 64-bit one
//! with everything of its own above 4 GiB, and the lines kept from Windows
//! (testdata/cc2263-windows.txt) must be among what they print, in order.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::commctrl::{add_image_list, ImageList, ImageLists};
use crate::win32::nt6::testing::{High, Sparse};
use crate::win32::{module::comctl32_exports, GuestMemoryAt};

mod arrays;
mod lists;

const MEASURED: &str = include_str!("../testdata/cc2263-windows.txt");

/// Where a 64-bit program's things are.
const HIGH: u64 = 0x2_F000_0000;
const NULL: u64 = 0;
/// No place in an array: as the probe's 0x7fffffff.
const END: u64 = 0x7FFF_FFFF;

/// The program's functions, by where they are after its base.
const ENUM: u64 = 0x9000;
const COMPARE: u64 = 0x9010;
const MERGE: u64 = 0x9020;
const SAVE: u64 = 0x9030;
const LOAD: u64 = 0x9040;
const ENUM_ITEM: u64 = 0x9050;
const COMPARE_ITEM: u64 = 0x9060;
const COMPARE_W: u64 = 0x9070;
const COMPARE_A: u64 = 0x9080;
const COMPARE_BYTES: u64 = 0x9090;
const READ: u64 = 0x90A0;
const WRITE: u64 = 0x90B0;
const SEEK: u64 = 0x90C0;

/// Its IStream, and the vtable.
const STREAM: u64 = 0xA000;
const VTABLE: u64 = 0xA100;

macro_rules! say {
    ($program:expr, $($text:tt)*) => {{
        let text = format!($($text)*);
        $program.out.push_str(&text);
    }};
}
use say;

struct Program {
    ctx: ApiContext,
    memory: Box<dyn GuestMemory>,
    base: u64,
    out: String,
    /// The item an enumeration stops at, the message a merge answers with
    /// NULL, the item a stream's function answers with `code`.
    stop: i32,
    null: u64,
    code: u32,
    stream: Vec<u8>,
    position: usize,
    /// Where the next text or buffer goes.
    next: u64,
}

impl GuestMemory for Program {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes_at(va, len)
    }
    fn write_bytes_at(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes_at(va, bytes)
    }
    fn ptr_size(&self) -> u32 {
        self.memory.ptr_size()
    }
    fn has_host(&self) -> bool {
        true
    }
    fn call_guest_wide(&mut self, function: u32, args: &[u64]) -> Option<u64> {
        self.call_guest_at(function.into(), args)
    }
    fn call_guest_at(&mut self, function: u64, args: &[u64]) -> Option<u64> {
        let n = |i: usize| args[i] as i32;
        let answer = |value: i32| Some(u64::from(value as u32));
        match function - self.base {
            ENUM => {
                say!(self, " ({},{})", n(0), n(1));
                answer(i32::from(n(0) != self.stop))
            }
            // An item is its key times 10 and a digit that tells equal
            // ones apart.
            COMPARE => {
                if n(2) == 99 {
                    say!(self, " ({}?{})", n(0), n(1));
                }
                answer(n(0) / 10 - n(1) / 10)
            }
            MERGE => {
                say!(self, " {}({},{},{})", n(0), n(1), n(2), n(3));
                Some(if args[0] == self.null { NULL } else { args[1] })
            }
            SAVE => {
                let (position, item) = (self.int_at(args[0]), self.pointer_at(args[0] + self.size()) as i32);
                assert_eq!(args[1], self.base + STREAM);
                say!(self, " ({position},{item},{})", n(2));
                if item == self.stop {
                    return Some(self.code.into());
                }
                self.put_in_stream(&item.to_le_bytes());
                Some(0)
            }
            LOAD => {
                let end = (self.position + 4).min(self.stream.len());
                // (0 when the stream is at its end.)
                let value = i32::from_le_bytes(self.stream[self.position..end].try_into().unwrap_or_default());
                self.position = end;
                let item = args[0] + self.size();
                let (position, before) = (self.int_at(args[0]), self.pointer_at(item));
                say!(self, " ({position},{before},{})", n(2));
                if value == self.stop {
                    return Some(self.code.into());
                }
                self.memory.write_ptr_at(item, value as u64)?;
                Some(0)
            }
            ENUM_ITEM => {
                let item = self.int_at(args[0]);
                say!(self, " ({item},{})", n(1));
                answer(i32::from(item != self.stop))
            }
            COMPARE_ITEM => answer(self.int_at(args[0]) / 10 - self.int_at(args[1]) / 10),
            wide_or_not @ (COMPARE_W | COMPARE_A) => {
                assert_eq!(args.len(), 2);
                let [a, b] = [0, 1].map(|i| self.text_at(args[i], wide_or_not == COMPARE_W));
                say!(self, " {{{a}?{b}}}");
                answer(i32::from(a != b))
            }
            COMPARE_BYTES => {
                let [a, b] = [0, 1].map(|i| self.memory.read_bytes_at(args[i], args[2] as usize).unwrap());
                say!(self, " {{{}}}", n(2));
                answer(i32::from(a != b))
            }
            READ => {
                let end = (self.position + n(2) as usize).min(self.stream.len());
                let bytes = self.stream[self.position..end].to_vec();
                self.position = end;
                self.memory.write_bytes_at(args[1], &bytes)?;
                self.memory.write_u32_at(args[3], bytes.len() as u32)?;
                Some(0)
            }
            WRITE => {
                let bytes = self.memory.read_bytes_at(args[1], n(2) as usize)?;
                self.put_in_stream(&bytes);
                self.memory.write_u32_at(args[3], bytes.len() as u32)?;
                Some(0)
            }
            SEEK => {
                // (A 32-bit call has the move as two arguments.)
                let (by, rest) = if self.size() == 8 { (args[1], &args[2..]) } else { (args[1] | args[2] << 32, &args[3..]) };
                self.position = match rest[0] {
                    0 => by as usize,
                    1 => self.position + by as usize,
                    origin => panic!("origin {origin}"),
                };
                self.memory.write_u64_at(rest[1], self.position as u64)?;
                Some(0)
            }
            other => panic!("a call of {other:x}"),
        }
    }
}

impl Program {
    fn new(x64: bool, version: u32) -> Program {
        let ctx = ApiContext::default();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = x64;
            shared.uxtheme.themed = version == 6;
        }
        let memory: Box<dyn GuestMemory> = if x64 { Box::new(High::new()) } else { Box::new(Sparse::new(4)) };
        let base = if x64 { HIGH } else { 0 };
        let mut program =
            Program { ctx, memory, base, out: String::new(), stop: 0, null: 0, code: 0, stream: Vec::new(), position: 0, next: base + 0x2_0000 };
        let size = program.size();
        program.memory.write_ptr_at(base + STREAM, base + VTABLE).unwrap();
        for (slot, method) in [(3, READ), (4, WRITE), (5, SEEK)] {
            program.memory.write_ptr_at(base + VTABLE + slot * size, base + method).unwrap();
        }
        program
    }

    fn size(&self) -> u64 {
        self.memory.ptr_size().into()
    }

    /// A call as the program's import makes it, its arguments counted.
    fn import(&mut self, name: &ImportName, args: &[u64]) -> u64 {
        let (ctx, x64) = (self.ctx.clone(), self.size() == 8);
        let dll = "COMCTL32.dll";
        let count = if x64 { SystemCalls::arg_count64(&ctx, dll, name) } else { SystemCalls::arg_count(&ctx, dll, name) };
        assert_eq!(count, Some(args.len()), "{name:?}");
        let args: Vec<u64> = args.iter().map(|&arg| if x64 { arg } else { arg & 0xFFFF_FFFF }).collect();
        let outcome = SystemCalls::call(&ctx, self, dll, name, &Args::from_wide(&args, x64), 0).unwrap_or_else(|| panic!("{name:?}"));
        if x64 { outcome.wide.unwrap_or(outcome.value.into()) } else { outcome.value.into() }
    }

    fn call(&mut self, ordinal: u16, args: &[u64]) -> u64 {
        self.import(&ImportName::Ordinal(ordinal), args)
    }

    /// A call that answers an `int`.
    fn int(&mut self, ordinal: u16, args: &[u64]) -> i32 {
        self.call(ordinal, args) as i32
    }

    fn named(&mut self, name: &str, args: &[u64]) -> u64 {
        self.import(&ImportName::ByName(name.into()), args)
    }

    /// Whether GetProcAddress may find `name` in the version of this
    /// program.
    fn found(&self, name: &str) -> bool {
        let import = match name.strip_prefix('#') {
            Some(ordinal) => ImportName::Ordinal(ordinal.parse().unwrap()),
            None => ImportName::ByName(name.into()),
        };
        let has = if self.size() == 8 { SystemCalls::arg_count64(&self.ctx, "COMCTL32.dll", &import) } else { SystemCalls::arg_count(&self.ctx, "COMCTL32.dll", &import) };
        has.is_some() && comctl32_exports("COMCTL32.dll", name, version_6(&self.ctx))
    }

    fn int_at(&mut self, at: u64) -> i32 {
        self.memory.read_u32_at(at).unwrap() as i32
    }

    fn pointer_at(&mut self, at: u64) -> u64 {
        self.memory.read_ptr_at(at).unwrap()
    }

    fn put(&mut self, bytes: &[u8]) -> u64 {
        let at = self.next;
        self.next += (bytes.len() as u64 + 16) & !7;
        self.memory.write_bytes_at(at, bytes).unwrap();
        at
    }

    /// An `int` of the program's.
    fn put_int(&mut self, value: i32) -> u64 {
        self.put(&value.to_le_bytes())
    }

    /// A text as an A or a W function takes it.
    fn put_text(&mut self, text: &str, wide: bool) -> u64 {
        let bytes: Vec<u8> = if wide {
            text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
        } else {
            // (The characters the probe has are Windows-1252's own.)
            text.chars().map(|c| c as u8).chain([0]).collect()
        };
        self.put(&bytes)
    }

    fn text_at(&mut self, at: u64, wide: bool) -> String {
        if wide {
            String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(self, at))
        } else {
            crate::win32::read_cstr_at(self, at).into_iter().map(char::from).collect()
        }
    }

    fn put_in_stream(&mut self, bytes: &[u8]) {
        let end = self.position + bytes.len();
        if self.stream.len() < end {
            self.stream.resize(end, 0);
        }
        self.stream[self.position..end].copy_from_slice(bytes);
        self.position = end;
    }

    fn block_size(&self, at: u64) -> u32 {
        self.ctx.shared.borrow().heap.size_of(u32::try_from(at).unwrap()).unwrap()
    }
}

/// A `key:` line's values in the order of their names: Windows and OTW
/// each enumerate them in their own.
fn canonical(line: &str) -> String {
    match line.split_once("key:") {
        Some((start, values)) => {
            let mut values: Vec<&str> = values.split_whitespace().collect();
            values.sort_unstable();
            format!("{start}key: {}", values.join(" "))
        }
        None => line.trim_end().to_owned(),
    }
}

/// Each section of the kept lines for `part` (`== part version widths`)
/// against what `run` prints.
fn replay(part: &str, run: fn(&mut Program)) {
    let mut sections = 0;
    for section in MEASURED.split("\n== ").skip(1) {
        let (title, lines) = section.split_once('\n').unwrap();
        let words: Vec<&str> = title.split(' ').collect();
        if words[0] != part {
            continue;
        }
        sections += 1;
        for &width in &words[2..] {
            let mut program = Program::new(width == "x64", words[1].parse().unwrap());
            run(&mut program);
            let mut printed = program.out.lines().map(canonical);
            for line in lines.lines().map(canonical) {
                assert!(printed.any(|other| other == line), "{title}, {width}: no \"{line}\" (or not in its place) in\n{}", program.out);
            }
        }
    }
    assert!(sections > 0, "{part}");
}

fn alloc(p: &mut Program) {
    for size in [0, 1, 5, 100, 70000] {
        let at = p.call(71, &[size]);
        let zeroed = p.memory.read_bytes_at(at, size as usize).unwrap().iter().all(|&byte| byte == 0);
        let (get, local) = (p.int(74, &[at]), p.block_size(at));
        say!(p, "Alloc {size}: a block zeroed {} GetSize {get} LocalSize {local} process heap 1", u8::from(zeroed));
        let freed = p.int(73, &[at]);
        say!(p, " Free {freed}\n");
        assert!(p.ctx.shared.borrow().heap.size_of(at as u32).is_none());
    }
    assert_eq!(p.call(71, &[u64::MAX]), 0);
    let error = p.ctx.shared.borrow().last_error;
    say!(p, "Alloc -1: NULL error {error}\n");
    let at = p.call(72, &[NULL, 10]);
    let size = p.int(74, &[at]);
    say!(p, "ReAlloc NULL 10: a block zeroed 1 size {size}\n");
    assert_eq!(p.memory.read_bytes_at(at, 10).unwrap(), [0; 10]);
    p.memory.write_bytes_at(at, &[7; 10]).unwrap();
    let at = p.call(72, &[at, 5000]);
    let (bytes, size) = (p.memory.read_bytes_at(at, 5000).unwrap(), p.int(74, &[at]));
    say!(p, "ReAlloc to 5000: a block kept {} rest zeroed {} size {size}\n", u8::from(bytes[9] == 7), u8::from(bytes[10..].iter().all(|&byte| byte == 0)));
    let at = p.call(72, &[at, 4]);
    let (bytes, size) = (p.memory.read_bytes_at(at, 4).unwrap(), p.int(74, &[at]));
    say!(p, "ReAlloc to 4: a block kept {} size {size}\n", u8::from(bytes[3] == 7));
    let at = p.call(72, &[at, 0]);
    let size = p.int(74, &[at]);
    say!(p, "ReAlloc to 0: {} size {size}\n", if at == 0 { "NULL" } else { "a block" });
    let at = p.call(72, &[NULL, 0]);
    say!(p, "ReAlloc NULL 0: {}\n", if at == 0 { "NULL" } else { "a block" });
    let (freed, size) = (p.int(73, &[NULL]), p.int(74, &[NULL]));
    say!(p, "Free NULL: {freed}\nGetSize NULL: {size}\n");
}

fn str(p: &mut Program) {
    const KINDS: [(&str, u16, bool); 2] = [("A", 233, false), ("W", 235, true)];
    for room in [0, 1, 3, 6, 7, 20, -1i64] {
        for (kind, get, wide) in KINDS {
            let text = p.put_text("abcdef", wide);
            let unit = if wide { 2 } else { 1 };
            let buffer = p.put_text(&"#".repeat(23), wide);
            let got = p.int(get, &[text, buffer, room as u64]);
            let shown = p.text_at(buffer, wide);
            let rest = if shown.len() < 23 { p.text_at(buffer + (shown.len() as u64 + 1) * unit, wide) } else { String::new() };
            say!(p, "Str_GetPtr{kind} abcdef {room}: {got} '{shown}' then '{rest}'\n");
        }
        for (kind, get, wide) in KINDS {
            let text = p.put_text("abcdef", wide);
            let got = p.int(get, &[text, NULL, room as u64]);
            say!(p, "Str_GetPtr{kind} abcdef NULL {room}: {got}\n");
        }
        for (kind, get, wide) in KINDS {
            let buffer = p.put_text(&"#".repeat(23), wide);
            let got = p.int(get, &[NULL, buffer, room as u64]);
            let shown = p.text_at(buffer, wide);
            say!(p, "Str_GetPtr{kind} NULL {room}: {got} '{shown}'\n");
        }
    }
    for (kind, set, wide) in [("A", 234, false), ("W", 236, true)] {
        let slot = p.put(&[0; 8]);
        for (case, text) in [("hello", Some("hello")), ("longer", Some("a longer text than before")), ("shorter", Some("ab")), ("empty", Some("")), ("NULL", None), ("NULL again", None)] {
            let before = p.pointer_at(slot);
            let text = text.map_or(NULL, |text| p.put_text(text, wide));
            let done = p.int(set, &[slot, text]);
            say!(p, "Str_SetPtr{kind} {case}: {done}");
            assert!(before == 0 || p.ctx.shared.borrow().heap.size_of(before as u32).is_none() || p.pointer_at(slot) == before, "the one before freed");
            match p.pointer_at(slot) {
                0 => say!(p, " (NULL)\n"),
                at => {
                    let (shown, size) = (p.text_at(at, wide), p.block_size(at));
                    say!(p, " '{shown}' GetSize {size}\n");
                }
            }
        }
    }
}

fn misc(p: &mut Program) {
    for size in [20u32, 32, 0, 16, 24, 40] {
        let info = p.put(&[0xCC; 40]);
        p.memory.write_u32_at(info, size).unwrap();
        let status = p.named("DllGetVersion", &[info]) as u32;
        let field: Vec<u32> = (0..8).map(|i| p.int_at(info + 4 * i) as u32).collect();
        if status == 0 {
            say!(p, "DllGetVersion size {size}: {status:08x}: {}.{}.{} platform {}; then {:08x} {:08x}{:08x}\n", field[1], field[2], field[3], field[4], field[5], field[7], field[6]);
        } else {
            assert_eq!(field[1..], [0xCCCC_CCCC; 7], "nothing written");
            say!(p, "DllGetVersion size {size}: {status:08x}\n");
        }
    }
    let status = p.named("DllGetVersion", &[NULL]) as u32;
    say!(p, "DllGetVersion NULL: {status:08x}\n");
    let own = p.named("RegisterClassNameW", &[NULL]);
    let error = p.ctx.shared.borrow().last_error;
    assert_eq!((own, error), (0, 87));
}

fn classes(p: &mut Program) {
    for class in ["msctls_progress32", "SysListView32", "ReBarWindow32", "SysLink", "Button", "ComboLBox", "#32770", "MDIClient", "RichEdit20W", "syslistview32"] {
        let name = p.put_text(class, true);
        let own = p.named("RegisterClassNameW", &[name]);
        say!(p, "RegisterClassNameW {class}: {own}\n");
    }
}

fn dragged(p: &mut Program, when: &str) {
    let points = p.put(&[-77i32; 4].map(i32::to_le_bytes).concat());
    let list = p.named("ImageList_GetDragImage", &[points, points + 8]);
    say!(p, "ImageList_GetDragImage {when}: ");
    if list == 0 {
        say!(p, "NULL");
    } else {
        let (count, width, height) = {
            let shared = p.ctx.shared.borrow();
            let list = &shared.ext.get::<ImageLists>()[&(list as u32)];
            (list.images.len(), list.width, list.height)
        };
        say!(p, "a list images {count} of {width}x{height}");
    }
    let at: Vec<i32> = (0..4).map(|i| p.int_at(points + 4 * i)).collect();
    say!(p, " at {},{} hot spot {},{}\n", at[0], at[1], at[2], at[3]);
}

fn image_list(p: &mut Program, width: i32, height: i32, flags: u32, count: usize) -> u64 {
    let ctx = p.ctx.clone();
    let mut list = ImageList::new(width, height, flags, 1, 1);
    let blank = list.blank();
    list.push(vec![blank; count]);
    add_image_list(&ctx, p, list).into()
}

fn image(p: &mut Program) {
    for flags in [0, 1, 4, 5, 8, 9, 0x10, 0x18, 0x19, 0x20, 0x21, 0xFE, 0xFF, 0x2001, 0x8021, 0x10021, 0x20021, 0x40001] {
        let list = p.named("ImageList_Create", &[16, 16, flags, 1, 1]);
        if list == 0 {
            say!(p, "ImageList_GetFlags created {flags:x}: no list\n");
        } else {
            let got = p.named("ImageList_GetFlags", &[list]);
            say!(p, "ImageList_GetFlags created {flags:x}: {got:x}\n");
            p.named("ImageList_Destroy", &[list]);
        }
    }
    // (No list above 4 GiB is one of OTW's, whatever its low half.)
    let list = image_list(p, 16, 16, 1, 0);
    let (none, other) = (p.named("ImageList_GetFlags", &[NULL]), if p.size() == 8 { HIGH + list } else { p.base + 0x100 });
    let other = p.named("ImageList_GetFlags", &[other]);
    say!(p, "ImageList_GetFlags NULL: {none:x}\nImageList_GetFlags not a list: {other:x}\n");

    let (a, c, big) = (image_list(p, 32, 24, 0x19, 3), image_list(p, 16, 16, 0x19, 2), image_list(p, 64, 64, 0x19, 1));
    let window = 0x100;
    let minus = |value: i32| i64::from(value) as u64;
    dragged(p, "before a drag");
    let r = p.named("ImageList_SetDragCursorImage", &[c, 0, 1, 2]);
    say!(p, "ImageList_SetDragCursorImage before a drag: {r}\n");
    let r = p.named("ImageList_BeginDrag", &[a, 1, 5, 6]);
    say!(p, "ImageList_BeginDrag: {r}\n");
    dragged(p, "in the drag");
    let r = p.named("ImageList_BeginDrag", &[a, 1, 5, 6]);
    say!(p, "ImageList_BeginDrag again: {r}\n");
    let r = p.named("ImageList_DragEnter", &[window, 40, 50]);
    say!(p, "ImageList_DragEnter 40,50: {r}\n");
    dragged(p, "entered");
    let r = p.named("ImageList_DragMove", &[60, 70]);
    say!(p, "ImageList_DragMove 60,70: {r}\n");
    dragged(p, "moved");
    for (case, list, index, x, y) in [
        ("0,0", c, 1, 0, 0),
        ("3,4", c, 1, 3, 4),
        ("-10,-7", c, 1, -10, -7),
        ("30,20", c, 1, 30, 20),
        ("of 64x64", big, 0, 0, 0),
        ("no such image", c, 9, 0, 0),
        ("NULL", NULL, 0, 0, 0),
    ] {
        let r = p.named("ImageList_SetDragCursorImage", &[list, index, minus(x), minus(y)]);
        say!(p, "ImageList_SetDragCursorImage {case}: {r}\n");
        dragged(p, "with it");
    }
    let r = p.named("ImageList_DragLeave", &[window]);
    say!(p, "ImageList_DragLeave: {r}\n");
    dragged(p, "left");
    let r = p.named("ImageList_DragMove", &[80, 90]);
    say!(p, "ImageList_DragMove outside: {r}\n");
    dragged(p, "moved outside");
    p.named("ImageList_EndDrag", &[]);
    dragged(p, "after EndDrag");
    let lists = p.ctx.shared.borrow().ext.get::<ImageLists>().len();
    let r = p.named("ImageList_BeginDrag", &[a, 7, 1, 1]);
    say!(p, "ImageList_BeginDrag no such image: {r}\n");
    dragged(p, "then");
    p.named("ImageList_EndDrag", &[]);
    let r = p.named("ImageList_BeginDrag", &[NULL, 0, 1, 1]);
    say!(p, "ImageList_BeginDrag NULL: {r}\n");
    dragged(p, "then");
    let (moved, entered) = (p.named("ImageList_DragMove", &[1, 2]), p.named("ImageList_DragEnter", &[window, 3, 4]));
    say!(p, "ImageList_DragMove no drag: {moved}\nImageList_DragEnter no drag: {entered}\n");
    p.named("ImageList_BeginDrag", &[a, 0, 2, 3]);
    dragged(p, "in the next drag");
    p.named("ImageList_EndDrag", &[]);
    assert_eq!(p.ctx.shared.borrow().ext.get::<ImageLists>().len(), lists, "every drag's own lists are gone");

    for (bits, flags) in [(1, 0), (4, 4), (8, 8), (24, 24), (32, 32)] {
        let list = image_list(p, 16, 16, flags, 0);
        let colours = p.put(&[0; 16]);
        let r = p.int(390, &[list, 0, 4, colours]);
        say!(p, "390 of a list of {bits} bits: {r}\n");
        if bits == 8 {
            let (cut, none) = (p.int(390, &[list, 254, 4, colours]), p.int(390, &[list, 0, 0, colours]));
            say!(p, "390 from 254, four: {cut}\n390 none: {none}\n");
        }
    }
    let r = p.int(390, &[NULL, 0, 4, p.base + 0x100]);
    say!(p, "390 NULL: {r}\n");
}

#[test]
fn the_memory_functions_answer_as_on_windows() {
    replay("alloc", alloc);
}

#[test]
fn str_get_ptr_and_str_set_ptr_answer_as_on_windows() {
    replay("str", str);
}

#[test]
fn the_versions_and_the_classes_are_those_of_windows() {
    replay("misc", misc);
    replay("classes", classes);
}

#[test]
fn the_dragged_image_is_where_windows_says() {
    replay("image", image);
}

/// cc2263.c "more": a table of (k, 255 - k, 99) set in an 8-bit list; an
/// image of (100, 150, 99) added after it shows as (103, 152, 99).
#[test]
fn an_image_added_after_a_colour_table_gets_its_nearest_colours() {
    for x64 in [false, true] {
        let mut p = Program::new(x64, 5);
        for (flags, seen) in [(8, 0x67_9863), (4, 0x0F_F063)] {
            let list = image_list(&mut p, 1, 1, flags, 0);
            let quads: Vec<u8> = (0..=255u8).flat_map(|k| [99, 255 - k, k, 0]).collect();
            let colours = p.put(&quads);
            assert_eq!(p.int(390, &[list, 0, 256, colours]), 1 << flags);
            let mut shared = p.ctx.shared.borrow_mut();
            let list = shared.ext.get_mut::<ImageLists>().get_mut(&(list as u32)).unwrap();
            let mut image = list.blank();
            image.image.pixels = vec![Some(0x64_9663)];
            list.push(vec![image.clone()]);
            list.put(0, image);
            assert_eq!(list.images[0].pixels, [Some(seen)], "{flags} bits");
        }
    }
}

/// Which version GetProcAddress finds each in, and that the ones without a
/// name are found by their ordinal alone.
#[test]
fn each_version_has_its_own_functions() {
    for x64 in [false, true] {
        let (five, six) = (Program::new(x64, 5), Program::new(x64, 6));
        for ordinal in (0..=1000).filter(|&ordinal| comctl32_ordinal(ordinal).is_some()) {
            let name = format!("#{ordinal}");
            let only_5 = (71..=74).contains(&ordinal);
            let only_6 = [343, 346, 347, 348].contains(&ordinal);
            assert_eq!((five.found(&name), six.found(&name)), (!only_6, !only_5), "{name}");
        }
        for name in ["DPA_Create", "DPA_Merge", "DSA_Create", "Str_SetPtrW", "FreeMRUList", "CreateMRUListW", "AddMRUStringW", "EnumMRUListW", "DllGetVersion", "RegisterClassNameW", "ImageList_GetFlags", "ImageList_GetDragImage", "ImageList_SetDragCursorImage"] {
            assert!(five.found(name) && six.found(name), "{name}");
        }
        for name in ["DPA_GetSize", "DSA_GetSize", "DSA_Clone", "DSA_Sort"] {
            assert!(!five.found(name) && six.found(name), "{name}");
        }
        for &name in NAMELESS {
            assert!(!five.found(name) && !six.found(name), "{name}");
        }
        // Ordinals GetProcAddress finds in neither version.
        assert!((350..=377).all(|ordinal| !six.found(&format!("#{ordinal}")) && !five.found(&format!("#{ordinal}"))));
    }
}
