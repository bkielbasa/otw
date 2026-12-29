//! An ARM64 program's `setjmp` and `longjmp` (#2733) run on the headless
//! runner's processor, against Windows on ARM's lines
//! (testdata/jump2733-windows-arm64.txt): the machine code of `jump2733.c`
//! (`scripts/windows-oracle/jump2733.s`) sets every register the calling
//! convention keeps, FPCR and FPSR, calls setjmp, then longjmp two frames
//! further in with other values in them, and stores what it finds each time
//! setjmp returns. Also out of a callback of the system's.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::jump_arm64_tests::{exported, measured};
use crate::kernel::context_arm64;
use crate::kernel::cpu_arm64::run_arm64;
use crate::kernel::image::Image;
use crate::kernel::pe::PeImage;
use crate::kernel::syscall::{Args, GenuineFirst, SystemCalls};
use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt, ImportName};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// jump2733.s's `round` and `mid`.
const ROUND: [u32; 72] = [
    0xA9B07BFD, 0xA90153F3, 0xA9025BF5, 0xA90363F7, 0xA9046BF9, 0xA90573FB, 0x6D0627E8, 0x6D072FEA, 0x6D0837EC,
    0x6D093FEE, 0xF90053E4, 0xF90057E5, 0xF9005BE6, 0xD53B4409, 0xD53B442A, 0xA90C2BE9, 0xAA0003F0, 0xAA0103E0,
    0x910403E9, 0xF100045F, 0x9A820121, 0xA9405073, 0xA9415875, 0xA9426077, 0xA9436879, 0xA944707B, 0xF940287D,
    0xAD442468, 0xAD452C6A, 0xAD46346C, 0xAD473C6E, 0xA945A869, 0xD51B4409, 0xD51B442A, 0xD63F0200, 0xF94053E9,
    0xA9005133, 0xA9015935, 0xA9026137, 0xA9036939, 0xA904713B, 0xF900293D, 0xAD042528, 0xAD052D2A, 0xAD06352C,
    0xAD073D2E, 0xD53B440A, 0xD53B442B, 0xA905AD2A, 0x910003EA, 0xA906A920, 0x91040129, 0xF90053E9, 0xB50000A0,
    0xF94057F0, 0xB4000070, 0xF9405BE0, 0xD63F0200, 0xA94C2BE9, 0xD51B4409, 0xD51B442A, 0x6D493FEE, 0x6D4837EC,
    0x6D472FEA, 0x6D4627E8, 0xA94573FB, 0xA9446BF9, 0xA94363F7, 0xA9425BF5, 0xA94153F3, 0xA8D07BFD, 0xD65F03C0,
];
const MID: [u32; 6] = [0xA9BF7BFD, 0xAA0003F0, 0xAA0103E0, 0xD63F0200, 0xA8C17BFD, 0xD65F03C0];
/// The program round them. `run(args)` loads round's seven arguments, the
/// first by its import slot; `after` and `back` are round's `after`.
///
/// ```text
/// entry:   stp x29, x30, [sp, #-16]!; adr x0, SET_ARGS; bl run
///          ldr x16, DONE; blr x16
/// run:     mov x9, x0; ldp x0, x1, [x9]; ldr x0, [x0]; ldp x2, x3, [x9, #16]
///          ldp x4, x5, [x9, #32]; ldr x6, [x9, #48]; b round
/// after:   mov x1, x0; adr x0, run; b mid
/// back:    ldr x16, BACK; br x16
/// handler: ldr x16, HANDLER; br x16
/// ```
const PROGRAM: [u32; 19] = [
    0xA9BF_7BFD, 0x1000_2FE0, 0x9400_0003, 0x5800_2870, 0xD63F_0200, 0xAA00_03E9, 0xA940_0520, 0xF940_0000, 0xA941_0D22, 0xA942_1524,
    0xF940_1926, 0x17FF_FF75, 0xAA00_03E1, 0x10FF_FF00, 0x17FF_FFBA, 0x5800_2730, 0xD61F_0200, 0x5800_2730, 0xD61F_0200,
];

const BASE: u32 = 0x40_0000;
/// The image's one section, and where in the image everything is.
const SECTION: u32 = 0x1000;
const SIZE: u32 = 0x3000;
const ENTRY: u32 = 0x1200;
const AFTER: u32 = 0x1230;
const BACK: u32 = 0x123C;
const HANDLER: u32 = 0x1244;
const UNWIND: u32 = 0x1400;
const PDATA: u32 = 0x1480;
const IMPORTS: u32 = 0x1500;
const SLOTS: u32 = 0x1700;
const SET_ARGS: u32 = 0x1800;
const JUMP_ARGS: u32 = 0x1840;
const AT_SET: u32 = 0x2000;
const AT_JUMP: u32 = 0x2100;
const UNUSED: u32 = 0x2200;
const OUT: u32 = 0x2400;
const BUFFER: u32 = 0x2800;

/// round's registers: X19-X29, FPCR, FPSR, X0, SP, 0, V8-V15.
type Regs = [u64; 32];

fn pattern(top: u64, fpcr: u64, fpsr: u64) -> Regs {
    let mut regs = [0; 32];
    for index in 0..11 {
        regs[index as usize] = top << 60 | 1 << 48 | (19 + index);
    }
    for index in 0..8 {
        regs[16 + 2 * index as usize] = (top + 1) << 60 | 2 << 48 | (8 + index);
        regs[17 + 2 * index as usize] = (top + 2) << 60 | 3 << 48 | (8 + index);
    }
    (regs[11], regs[12]) = (fpcr, fpsr);
    regs
}

/// A value as jump2733.c names it.
fn named(value: u64) -> String {
    let (top, kind, number) = (value >> 60, value >> 48 & 0xFFF, value & 0xFF);
    if value >> 8 & 0xFF_FFFF_FFFF == 0 && (1..=3).contains(&kind) {
        let name = ["x", "d", "h"][kind as usize - 1];
        match top {
            _ if top == 7 + kind => return format!("{name}{number}"),
            _ if top == 11 + kind => return format!("{name}{number}'"),
            1 => return format!("e:{name}{number}"),
            _ => {}
        }
    }
    format!("0x{value:X}")
}

/// How a round goes.
#[derive(Clone, Copy, Default)]
struct Round {
    /// The buffer changed before the jump, as the `edited` line's.
    edited: bool,
    /// The jump is made in a callback of the system's.
    from_callback: bool,
    /// setjmp's second argument (1: the frame round was entered with).
    frame: u64,
    value: u64,
}

/// The system: OTW's own, and the probe's calls.
struct Calls {
    system: ApiContext,
    round: Round,
    /// The language handler's calls, as the probe prints them.
    handled: RefCell<Vec<String>>,
    /// Each return of setjmp's.
    returns: Cell<[Regs; 2]>,
    /// The system calls made.
    made: Cell<u32>,
}

/// More system calls than any round here makes.
const MOST_CALLS: u32 = 50;

impl Calls {
    fn handler(&self, memory: &mut dyn GuestMemory, record: u64, frame: u64, context: u64, dispatcher: u64) {
        let word = |memory: &mut dyn GuestMemory, at: u64| memory.read_u64_at(at).unwrap();
        let half = |memory: &mut dyn GuestMemory, at: u64| memory.read_u32_at(at).unwrap();
        let buffer = u64::from(BASE + BUFFER);
        let (code, flags, count) = (half(memory, record), half(memory, record + 4), half(memory, record + 0x18));
        let first = if count > 0 { word(memory, record + 0x20) } else { 0 };
        let address = word(memory, record + 0x10);
        let (control, target) = (word(memory, dispatcher), word(memory, dispatcher + 0x20));
        let (buffer_frame, buffer_lr) = (word(memory, buffer), word(memory, buffer + 0x68));
        let context = context_arm64::read(memory, context as u32);
        let fpcr = memory.full_registers().unwrap().fpcr;
        self.handled.borrow_mut().push(format!(
            "{} code 0x{code:08X} flags 0x{flags:X} params {count} info0 {} addr {} chain {} targetpc {} frame-Frame {:+} context sp-Frame {:+} fpcr 0x{fpcr:X}",
            if control < u64::from(BASE + SECTION) + 4 * ROUND.len() as u64 { "round" } else { "mid" },
            if first == buffer { "buffer" } else { "other" },
            if address == 0 { "0" } else { "some" },
            u32::from(word(memory, record + 8) != 0),
            if target == buffer_lr { "Lr" } else { "other" },
            frame.wrapping_sub(buffer_frame) as i64,
            context.arm64_sp.wrapping_sub(buffer_frame) as i64,
        ));
    }
}

impl SystemCalls for Calls {
    fn arg_count(&self, dll: &str, name: &ImportName) -> Option<usize> {
        if dll.eq_ignore_ascii_case("probe.dll") { Some(4) } else { self.system.arg_count64(dll, name) }
    }

    fn call(&self, memory: &mut dyn GuestMemory, dll: &str, name: &ImportName, args: &Args, caller: u32) -> Option<ApiOutcome> {
        // (A program that goes round, setjmp returning for good, ends.)
        self.made.set(self.made.get() + 1);
        if self.made.get() > MOST_CALLS {
            return Some(ApiOutcome { value: 0, wide: None, arg_count: 4, exit_code: Some(99) });
        }
        match name.as_str()? {
            "Done" => {
                let bytes = memory.read_bytes(BASE + OUT, 0x200)?;
                let word = |index: usize| u64::from_le_bytes(bytes[index * 8..index * 8 + 8].try_into().unwrap());
                self.returns.set([std::array::from_fn(word), std::array::from_fn(|index| word(32 + index))]);
                return Some(ApiOutcome { value: 0, wide: None, arg_count: 4, exit_code: Some(0) });
            }
            // A callback of the system's, whose caller goes on after it.
            "Back" => {
                assert_eq!(memory.call_guest_at((BASE + AFTER).into(), &[args.wide(0)]), None, "left by a longjmp");
                return Some(ApiOutcome::new(0, 4));
            }
            "Handler" => {
                self.handler(memory, args.wide(0), args.wide(1), args.wide(2), args.wide(3));
                // ExceptionContinueSearch
                return Some(ApiOutcome::new(1, 4));
            }
            "longjmp" if self.round.edited => {
                let buffer = u64::from(BASE + BUFFER);
                memory.write_u64_at(buffer + 0x18, 0x1001_0000_0000_0014)?;
                memory.write_u64_at(buffer + 0x88, 0x1002_0000_0000_0009)?;
                memory.write_u64_at(buffer + 0x78, 0x0000_0008_0100_0000)?;
            }
            _ => {}
        }
        self.system.call(memory, dll, name, args, caller)
    }
}

/// The program, calling `dll`'s `setjmp`.
fn program(dll: &str, setjmp: &str, round: Round) -> Image {
    let mut file = vec![0u8; 0x200 + SIZE as usize];
    let put = |file: &mut Vec<u8>, at: usize, bytes: &[u8]| file[at..at + bytes.len()].copy_from_slice(bytes);
    let half = |file: &mut Vec<u8>, at: usize, value: u32| file[at..at + 4].copy_from_slice(&value.to_le_bytes());
    put(&mut file, 0, b"MZ");
    half(&mut file, 0x3C, 0x40);
    put(&mut file, 0x40, b"PE\0\0");
    // Machine, one section, the optional header's size, an executable.
    put(&mut file, 0x44, &[0x64, 0xAA, 1, 0]);
    put(&mut file, 0x54, &[0xF0, 0, 0x22, 0]);
    let optional = 0x58;
    put(&mut file, optional, &[0x0B, 0x02]);
    for (at, value) in [(16, ENTRY), (24, BASE), (32, 0x1000), (36, 0x200), (56, SECTION + SIZE), (60, 0x200), (72, 0x10_0000), (80, 0x1000), (108, 16)] {
        half(&mut file, optional + at, value);
    }
    // Subsystem: console. The import and exception directories.
    put(&mut file, optional + 68, &[3, 0]);
    for (index, at, size) in [(1, IMPORTS, 60), (3, PDATA, 16)] {
        half(&mut file, optional + 112 + index * 8, at);
        half(&mut file, optional + 112 + index * 8 + 4, size);
    }
    let section = optional + 0xF0;
    put(&mut file, section, b".text");
    for (at, value) in [(8, SIZE), (12, SECTION), (16, SIZE), (20, 0x200), (36, 0xE000_0020)] {
        half(&mut file, section + at, value);
    }

    let mut place = |rva: u32, words: &[u32]| {
        for (index, word) in words.iter().enumerate() {
            half(&mut file, (rva - SECTION) as usize + 0x200 + index * 4, *word);
        }
    };
    place(SECTION, &ROUND);
    place(SECTION + 4 * ROUND.len() as u32, &MID);
    place(ENTRY, &PROGRAM);
    // Each with the handler, one epilog at its end, and its prolog's codes.
    place(UNWIND, &[72 | 1 << 20 | 1 << 21 | 5 << 27, 0x10D9_92D9, 0x0CD8_8ED8, 0x88C9_0ACA, 0x84C8_06C9, 0xE49F_02C8, HANDLER]);
    place(UNWIND + 0x20, &[6 | 1 << 20 | 1 << 21 | 1 << 27, 0xE3E3_E481, HANDLER]);
    place(PDATA, &[SECTION, UNWIND, SECTION + 4 * ROUND.len() as u32, UNWIND + 0x20]);

    let args = |rva: u32, place: &mut dyn FnMut(u32, &[u32]), values: [u64; 7]| {
        let words: Vec<u32> = values.iter().flat_map(|value| [*value as u32, (value >> 32) as u32]).collect();
        place(rva, &words);
    };
    let at = |rva: u32| u64::from(BASE + rva);
    let after = if round.from_callback { BACK } else { AFTER };
    args(SET_ARGS, &mut place, [at(SLOTS), at(BUFFER), round.frame, at(AT_SET), at(OUT), at(after), at(JUMP_ARGS)]);
    args(JUMP_ARGS, &mut place, [at(SLOTS + 8), at(BUFFER), round.value, at(AT_JUMP), at(UNUSED), 0, 0]);
    for (rva, regs) in [(AT_SET, pattern(8, 0x0040_0000, 0x10)), (AT_JUMP, pattern(12, 0x0180_0000, 0x0800_0002))] {
        let words: Vec<u32> = regs.iter().flat_map(|value| [*value as u32, (value >> 32) as u32]).collect();
        place(rva, &words);
    }
    place(BUFFER, &[0xCCCC_CCCC; 64]);

    // Two import descriptors, their names' tables the slots' own.
    let mut names = IMPORTS + 60;
    let mut text = |file: &mut Vec<u8>, hint: usize, name: &str| {
        let rva = names;
        put(file, (rva - SECTION) as usize + 0x200 + hint, name.as_bytes());
        names += ((hint + name.len() + 2) & !1) as u32;
        rva
    };
    for (index, slots, dll, functions) in [(0, SLOTS, dll, &[setjmp, "longjmp"][..]), (1, SLOTS + 0x18, "probe.dll", &["Done", "Back", "Handler"][..])] {
        let descriptor = (IMPORTS - SECTION) as usize + 0x200 + index * 20;
        let name = text(&mut file, 0, dll);
        half(&mut file, descriptor + 12, name);
        half(&mut file, descriptor + 16, slots);
        for (slot, function) in functions.iter().enumerate() {
            let name = text(&mut file, 2, function);
            half(&mut file, (slots - SECTION) as usize + 0x200 + slot * 8, name);
        }
    }
    Image::load(vec![("JUMP.EXE".into(), PeImage::parse(file).unwrap())], "JUMP.EXE", &GenuineFirst, &[]).unwrap()
}

/// What the program did: its exit code, the handler's lines, and the
/// registers at each return of setjmp's.
fn run(dll: &str, setjmp: &str, round: Round) -> (u32, Vec<String>, [Regs; 2]) {
    let mut system = ApiContext::default();
    system.image_base = BASE;
    {
        let mut shared = system.shared.borrow_mut();
        (shared.x64, shared.arm64) = (true, true);
    }
    let calls = Rc::new(Calls { system, round, handled: RefCell::default(), returns: Cell::new([[0; 32]; 2]), made: Cell::new(0) });
    let result = run_arm64(&program(dll, setjmp, round), calls.clone(), None).unwrap();
    let handled = calls.handled.take();
    (result.exit_code, handled, calls.returns.get())
}

/// As the probe's `show_regs`.
fn shown(regs: &Regs, first: &Regs) -> String {
    let x: Vec<String> = regs[..11].iter().map(|&value| named(value)).collect();
    let v: Vec<String> = regs[16..].chunks(2).map(|v| format!("{}/{}", named(v[0]), named(v[1]))).collect();
    let sp = regs[14].wrapping_sub(first[14]) as i64;
    format!("returned 0x{:X} sp {sp:+} {} {} fpcr 0x{:X} fpsr 0x{:X}", regs[13], x.join(" "), v.join(" "), regs[11], regs[12])
}

/// A measured handler line without the frame's distance from the target's:
/// the probe has C functions between, the program here none.
fn undistanced(line: &str) -> (String, String) {
    let (what, rest) = line.split_once(" frame-Frame ").unwrap();
    (what.to_string(), rest.rsplit_once(" fpcr ").unwrap().1.to_string())
}

/// OTW's own DLLs with the functions.
fn own() -> impl Iterator<Item = (&'static str, &'static str)> {
    exported().into_iter().filter(|(dll, _)| *dll != "vcruntime140.dll")
}

/// The handlers' calls of a jump to round's frame.
fn check_handled(handled: &[String], what: &str) {
    // (The first three: the others are a jump to a frame of 0.)
    let windows = measured("regs", "handler");
    assert_eq!(handled.len(), 3, "{what}: {handled:#?}");
    for (ours, theirs) in handled.iter().zip(&windows) {
        assert_eq!(undistanced(ours), undistanced(theirs), "{what}");
    }
    assert_eq!(handled[2], windows[2], "{what}: the target's own frame");
}

#[test]
fn longjmp_unwinds_and_gives_back_every_register_the_buffer_has() {
    for (dll, setjmp) in own() {
        for (what, edited) in [("unwind", false), ("edited", true)] {
            let (exit, handled, [first, second]) = run(dll, setjmp, Round { edited, frame: 1, value: 5, ..Round::default() });
            assert_eq!(exit, 0);
            assert_eq!(shown(&first, &first), measured("regs", "set")[0], "{dll}");
            assert_eq!(shown(&second, &first), measured("regs", what)[0], "{dll} {what}");
            check_handled(&handled, dll);
        }
    }
}

#[test]
fn longjmp_out_of_a_callback_ends_it_and_gives_back_the_registers() {
    for (dll, setjmp) in own() {
        let (exit, handled, [first, second]) = run(dll, setjmp, Round { from_callback: true, frame: 1, value: 5, ..Round::default() });
        assert_eq!(exit, 0);
        assert_eq!(shown(&second, &first), measured("regs", "unwind")[0], "{dll}");
        check_handled(&handled, dll);
    }
}

#[test]
fn setjmp_returns_the_int_longjmp_was_given_or_1() {
    let lines = measured("value", "value");
    assert_eq!(lines.len(), 5);
    let hex = |text: &str| u64::from_str_radix(text.trim_start_matches("0x"), 16).unwrap();
    for line in lines {
        let (value, returned) = line.strip_prefix("longjmp ").unwrap().split_once(": setjmp ").unwrap();
        let (exit, _, [_, second]) = run("ucrtbase.dll", "__intrinsic_setjmpex", Round { frame: 1, value: hex(value), ..Round::default() });
        assert_eq!(exit, 0);
        assert_eq!(second[13], hex(returned), "longjmp({value})");
    }
}

#[test]
fn a_jump_to_a_frame_of_0_unwinds_everything_and_ends_the_program() {
    let windows: Vec<(String, String)> = measured("regs", "handler").into_iter().skip(3).map(code_and_flags).collect();
    assert_eq!(windows.len(), 6);
    let (exit, handled, [_, second]) = run("msvcrt.dll", "_setjmpex", Round { value: 5, ..Round::default() });
    // The probe's jump was made one frame further out: round, then round.
    let ours: Vec<(String, String)> = handled.iter().filter(|line| line.starts_with("round")).map(|line| code_and_flags(line)).collect();
    assert_eq!(ours, windows);
    assert_eq!(handled.len(), 9, "{handled:#?}");
    assert_eq!(exit as i32, -1073741569, "as the probe's exit line");
    assert_eq!(second, [0; 32], "setjmp does not return again");
}

/// A handler line's exception code and flags.
fn code_and_flags(line: &str) -> (String, String) {
    let words: Vec<&str> = line.split(' ').collect();
    (words[2].to_string(), words[4].to_string())
}
