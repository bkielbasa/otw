//! For the tests of the Find, Replace, Print and Page Setup dialogs
//! (#2643): a 32-bit process, or a 64-bit one whose structures, texts and
//! hook are above 4 GiB, and the lines Windows printed
//! (`testdata/prndlg2643-windows.txt`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::{filedlg, user, ApiContext, GuestMemory};

pub const KEPT: &str = include_str!("../../../otw-win32-core/src/win32/testdata/prndlg2643-windows.txt");

/// The lines Windows printed for a case of the probe.
pub fn case(name: &str) -> Vec<&'static str> {
    let header = format!("case {name}");
    let lines: Vec<&str> = KEPT.lines().skip_while(|line| *line != header).skip(1).take_while(|line| !line.starts_with("case ") && !line.starts_with('#')).map(str::trim).collect();
    assert!(!lines.is_empty(), "no case {name}");
    lines
}

/// A case's first line that starts with `start`, without it.
pub fn kept(name: &str, start: &str) -> &'static str {
    case(name).into_iter().find_map(|line| line.strip_prefix(start)).unwrap_or_else(|| panic!("case {name} has no line {start:?}"))
}

/// "control ID: class=C style=S at=X,Y size=WxH" of a case, the style
/// left out.
#[derive(Clone, Copy, Debug)]
pub struct Kept {
    pub id: u32,
    pub class: &'static str,
    pub rect: (i32, i32, i32, i32),
}

pub fn kept_controls(name: &str) -> Vec<Kept> {
    let field = |line: &'static str, key: &str| line.split(key).nth(1).unwrap().split(' ').next().unwrap();
    let pair = |text: &str, between: char| {
        let (a, b) = text.split_once(between).unwrap();
        (a.parse::<i32>().unwrap(), b.parse::<i32>().unwrap())
    };
    let lines = case(name).into_iter().filter_map(|line| line.strip_prefix("control "));
    lines
        .map(|line| {
            let ((x, y), (w, h)) = (pair(field(line, " at="), ','), pair(field(line, " size="), 'x'));
            Kept {
                id: u32::from_str_radix(line.split(':').next().unwrap(), 16).unwrap(),
                class: field(line, "class="),
                rect: (x, y, w, h),
            }
        })
        .collect()
}

/// A call into the program: the function, its arguments; the answer.
pub type Calls = Box<dyn FnMut(&mut Memory, u64, &[u64]) -> u64>;

/// Functions of the program: the owner's window procedure, and an
/// object's methods from here on, 16 apart.
pub const OWNER_PROC: u32 = 0x5100_0000;
pub const METHODS: u64 = 0x5200_0000;

pub struct Memory {
    bytes: std::collections::BTreeMap<u64, u8>,
    x64: bool,
    next_region: u32,
    /// What the hook is called at.
    hook_at: u32,
    pub calls: Option<Calls>,
}

impl Memory {
    pub fn new(ctx: &ApiContext, x64: bool) -> Self {
        let mut m = Memory { bytes: Default::default(), x64, next_region: 0x3000_0000, hook_at: 0, calls: None };
        let hook = m.hook();
        m.hook_at = crate::win32::x64::code(ctx, &mut m, hook);
        m
    }

    /// The program's hook, as it has it in its structure.
    pub fn hook(&self) -> u64 {
        if self.x64 { 0x1_4000_1230 } else { 0x5000_0000 }
    }

    /// Where the program has its data at `offset`.
    pub fn at(&self, offset: u64) -> u64 {
        if self.x64 { 0x8_0000_0000 + offset } else { offset }
    }

    /// Whether `func` is the hook.
    pub fn is_hook(&self, func: u64) -> bool {
        func == self.hook() || func == u64::from(self.hook_at)
    }

    pub fn put_ptr(&mut self, va: u64, value: u64) {
        let size = self.ptr_size() as usize;
        self.write_bytes_at(va, &value.to_le_bytes()[..size]);
    }

    pub fn put_text(&mut self, va: u64, text: &str, wide: bool) {
        let text = format!("{text}\0");
        let bytes = if wide { text.encode_utf16().flat_map(u16::to_le_bytes).collect() } else { text.into_bytes() };
        self.write_bytes_at(va, &bytes);
    }

    pub fn text(&mut self, va: u64, wide: bool) -> String {
        if wide {
            String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(self, va))
        } else {
            String::from_utf8(crate::win32::read_cstr_at(self, va)).unwrap()
        }
    }

    /// Nothing may be written where the low halves of the program's
    /// addresses point.
    pub fn low_halves_untouched(&self) {
        if self.x64 {
            let written: Vec<u64> = self.bytes.range(..0x10_0000).map(|(&a, _)| a).take(4).collect();
            assert!(written.is_empty(), "written at the low halves: {written:x?}");
        }
    }

    fn enter(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        let mut calls = self.calls.take()?;
        let answer = calls(self, func, args);
        self.calls = Some(calls);
        Some(answer)
    }
}

impl GuestMemory for Memory {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.read_bytes_at(u64::from(va), len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.write_bytes_at(u64::from(va), bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn ptr_size(&self) -> u32 {
        if self.x64 { 8 } else { 4 }
    }
    fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        Some((0..len as u64).map(|i| self.bytes.get(&(va + i)).copied().unwrap_or(0)).collect())
    }
    fn write_bytes_at(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        for (i, &b) in bytes.iter().enumerate() {
            self.bytes.insert(va + i as u64, b);
        }
        Some(())
    }
    fn map_region(&mut self, _preferred: u32, size: u32) -> Option<u32> {
        let at = self.next_region;
        self.next_region += (size + 0xFFFF) & !0xFFFF;
        Some(at)
    }
    fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
        let args: Vec<u64> = args.iter().map(|&arg| u64::from(arg)).collect();
        self.enter(u64::from(func), &args).map(|value| value as u32)
    }
    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        self.enter(u64::from(func), args)
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        self.enter(func, args)
    }
}

/// The built-in window procedures and classes and a screen.
pub fn context(x64: bool) -> ApiContext {
    let procs: Vec<(u32, &str)> = crate::win32::BUILTIN_PROCS.iter().enumerate().map(|(i, &name)| (0x7000_0000 + i as u32 * 4, name)).collect();
    let ctx = ApiContext {
        procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        ..ApiContext::default()
    };
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    ctx.shared.borrow_mut().x64 = x64;
    ctx
}

/// The program's window, its procedure [`OWNER_PROC`].
pub fn owner(ctx: &ApiContext, m: &mut Memory) -> u32 {
    let owner = user::create_window(ctx, m, user::CreateParams { class: "Static".into(), style: 0x8000_0000, width: 200, height: 100, ..user::CreateParams::default() });
    ctx.shared.borrow_mut().gui.window_mut(owner).unwrap().wndproc = OWNER_PROC;
    owner
}

/// Keys the keyboard gives (`\n` Enter, `\x1b` Escape), and someone to
/// ask.
pub fn keys(ctx: &ApiContext, text: &str) {
    let mut shared = ctx.shared.borrow_mut();
    for key in text.chars() {
        let vk = if key == '\n' { 13 } else { key as u32 };
        shared.gui.input.push_back(crate::win32::RawInput::Key { vk, down: true, ch: Some(vk), origin: None, given: None });
        shared.gui.input.push_back(crate::win32::RawInput::Key { vk, down: false, ch: None, origin: None, given: None });
    }
    shared.gui.script = Some(["t 30"].map(String::from).into());
}

/// COMDLG32's `name` of the structure at `at`: its answer, and
/// CommDlgExtendedError.
pub fn call(ctx: &ApiContext, m: &mut Memory, name: &str, at: u64) -> (u32, u32) {
    let args = if m.x64 { Args::from_wide(&[at], true) } else { Args::narrow(&[at as u32]) };
    let outcome = SystemCalls::call(ctx, m, "COMDLG32.dll", &ImportName::ByName(name.into()), &args, 0);
    let value = outcome.unwrap_or_else(|| panic!("{name} not handled")).value;
    (value, filedlg::extended_error(ctx))
}
