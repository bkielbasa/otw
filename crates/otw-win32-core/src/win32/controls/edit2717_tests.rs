//! An edit of a class of the program's own (#2717): Delphi registers
//! TNewEdit with a procedure of its own that hands each message on to the
//! one GetClassInfo gave for "Edit", and gives CreateWindowEx the text the
//! control has by then. Double Commander's setup has its Start menu
//! folder so.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::nt6::testing::Sparse;
use crate::win32::x64::{View, WNDCLASSEX};

const PROGRAM: u32 = 0x0040_0000;
const OWN_PROC: u32 = 0x0040_1000;
const CLASS: u32 = 0x2_0000;
const NAME: u32 = 0x2_1000;
const TEXT: u32 = 0x2_2000;

/// Where the edit's own procedure is.
const EDIT: u32 = 0x7F00_0300;

/// A program whose window procedure hands on to the edit's.
struct Program {
    ctx: ApiContext,
    memory: Sparse,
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
    fn ptr_size(&self) -> u32 {
        self.memory.ptr_size()
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        let args: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
        self.call_guest_wide(func, &args).map(|result| result as u32)
    }
    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        assert_eq!(func, OWN_PROC);
        Some(self.call("CallWindowProcW", &[&[u64::from(EDIT)], args].concat()))
    }
}

impl Program {
    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        let (ctx, x64) = (self.ctx.clone(), self.ptr_size() == 8);
        let outcome = SystemCalls::call(&ctx, self, "USER32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), x64), 0).unwrap_or_else(|| panic!("{name}"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    }

    fn wide(&mut self, va: u32, text: &str) -> u64 {
        let bytes: Vec<u8> = text.encode_utf16().chain(Some(0)).flat_map(u16::to_le_bytes).collect();
        self.memory.write_bytes(va, &bytes).unwrap();
        u64::from(va)
    }
}

#[test]
fn an_edit_of_the_programs_own_class_has_the_text_it_was_made_with() {
    for x64 in [false, true] {
        let ctx = ApiContext { image_base: PROGRAM, ..super::tests::classes_ctx() };
        ctx.shared.borrow_mut().x64 = x64;
        let mut program = Program { ctx, memory: Sparse::new(if x64 { 8 } else { 4 }) };
        let name = program.wide(NAME, "TNewEdit");
        let view = View::new(&program, &WNDCLASSEX, CLASS);
        for (field, value) in [(0, u64::from(WNDCLASSEX.size(x64))), (2, u64::from(OWN_PROC)), (5, u64::from(PROGRAM)), (10, name)] {
            view.set_wide(&mut program, field, value);
        }
        assert_ne!(program.call("RegisterClassExW", &[u64::from(CLASS)]), 0);
        for text in ["Double Commander", "Menedżer 😀", ""] {
            let given = program.wide(TEXT, text);
            let hwnd = program.call("CreateWindowExW", &[0, name, given, 0x8000_00C0, 0, 0, 332, 21, 0, 0, u64::from(PROGRAM), 0]);
            assert_ne!(hwnd, 0);
            let units = text.encode_utf16().count() as u64;
            assert_eq!(program.call("GetWindowTextLengthW", &[hwnd]), units, "{text:?} x64 {x64}");
            assert_eq!(program.call("GetWindowTextW", &[hwnd, u64::from(TEXT) + 0x800, 64]), units);
            let bytes = program.memory.read_bytes(TEXT + 0x800, units as usize * 2).unwrap();
            let read: Vec<u16> = bytes.chunks(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
            assert_eq!(String::from_utf16(&read).unwrap(), text, "x64 {x64}");
        }
    }
}
