//! NormalizeString and IsNormalizedString against what Windows printed for
//! `norm2572.c` (#2572): every kept line, called in a 32-bit program and,
//! with its text above 4 GiB, in a 64-bit one.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::syscall::{Args, SystemCalls};
use crate::kernel::pe::ImportName;
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory};

const ANSWERS: &str = include_str!("../../testdata/norm2572-windows.txt");
const MARK: u32 = 48879;

struct Program {
    ctx: ApiContext,
    memory: High,
    x64: bool,
    heap: u64,
}

impl Program {
    fn new(x64: bool) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        Program { ctx, memory: High::new(), x64, heap: if x64 { 0x8_0000_0000 } else { 0x10_0000 } }
    }

    fn put(&mut self, at: u64, units: &[u16]) {
        let bytes: Vec<u8> = units.iter().flat_map(|unit| unit.to_le_bytes()).collect();
        self.memory.write_bytes_at(at, &bytes).unwrap();
    }

    fn get(&mut self, at: u64, count: usize) -> Vec<u16> {
        let bytes = self.memory.read_bytes_at(at, count * 2).unwrap();
        bytes.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect()
    }

    /// The return as the program's `int`, and the last error.
    fn call(&mut self, name: &str, args: &[u64]) -> (i32, u32) {
        self.system("SetLastError", &[u64::from(MARK)]);
        let value = self.system(name, args);
        (value as i32, self.system("GetLastError", &[]))
    }

    fn system(&mut self, name: &str, args: &[u64]) -> u32 {
        let args = Args::new(args.to_vec(), self.x64);
        let outcome = SystemCalls::call(&self.ctx, &mut self.memory, "KERNEL32.dll", &ImportName::ByName(name.into()), &args, 0);
        outcome.unwrap_or_else(|| panic!("{name} not handled")).value
    }
}

fn units(word: &str) -> Vec<u16> {
    word.split(',').filter(|unit| !unit.is_empty()).map(|unit| u16::from_str_radix(unit, 16).unwrap()).collect()
}

fn listed(text: &[u16]) -> String {
    text.iter().map(|unit| format!("{unit:X}")).collect::<Vec<_>>().join(",")
}

/// "FORM LENGTH [ROOM] SOURCE = RETURN ..." as (the numbers before the
/// source, the source or none for NULL, what follows "= ").
fn parts(line: &str, numbers: usize) -> (Vec<i64>, Option<Vec<u16>>, &str) {
    let (before, after) = line.split_once(" = ").unwrap();
    let mut words = before.split(' ').skip(1);
    let numbers: Vec<i64> = words.by_ref().take(numbers).map(|word| word.parse().unwrap()).collect();
    let source = words.next().unwrap_or("");
    (numbers, (source != "null").then(|| units(source)), after)
}

fn norm(program: &mut Program, line: &str) {
    let (numbers, source, answer) = parts(line, 3);
    let [form, length, room] = numbers[..] else { panic!("{line}") };
    let (at, out) = (program.heap, program.heap + 0x8000);
    program.put(at, source.as_deref().unwrap_or_default());
    program.put(out, &[0x2A2A; 2100]);
    let pointer = if source.is_some() { at } else { 0 };
    // Room -2 is printed for no buffer at all.
    let (buffer, size) = if room == -2 { (0, 0) } else { (out, room as u32 as u64) };
    let length = length as u32 as u64;
    let (result, error) = program.call("NormalizeString", &[form as u32 as u64, pointer, length, buffer, size]);
    let mut got = format!("{result} {error}");
    if room > 0 && result > 0 && result <= 64 {
        let text = program.get(out, result as usize + 1);
        got += &format!(" {} next {:X}", listed(&text[..result as usize]), text[result as usize]);
    } else if room > 0 && result > 64 {
        let text = program.get(out, result as usize);
        let hash = text.iter().fold(2_166_136_261u32, |hash, &unit| (hash ^ u32::from(unit)).wrapping_mul(16_777_619));
        got += &format!(" hash {hash:08X}");
    } else if room > 0 {
        got += &format!(" left {}", listed(&program.get(out, room.min(8) as usize)));
    }
    assert_eq!(got, answer, "{line} (x64 {})", program.x64);
}

fn is(program: &mut Program, line: &str) {
    let (numbers, source, answer) = parts(line, 2);
    let [form, length] = numbers[..] else { panic!("{line}") };
    program.put(program.heap, source.as_deref().unwrap_or_default());
    let pointer = if source.is_some() { program.heap } else { 0 };
    let (result, error) = program.call("IsNormalizedString", &[form as u32 as u64, pointer, length as u32 as u64]);
    assert_eq!(format!("{result} {error}"), answer, "{line} (x64 {})", program.x64);
}

/// "size FORM UNIT COUNT = ESTIMATE 0 one R E full N [short R E exact R E]".
fn size(program: &mut Program, line: &str) {
    let words: Vec<&str> = line.split(' ').collect();
    let form: u64 = words[1].parse().unwrap();
    let count: u64 = words[3].parse().unwrap();
    let (at, out) = (program.heap, program.heap + 0x8000);
    program.put(at, &vec![u16::from_str_radix(words[2], 16).unwrap(); count as usize]);
    let (estimate, error) = program.call("NormalizeString", &[form, at, count, 0, 0]);
    let (one, one_error) = program.call("NormalizeString", &[form, at, count, out, 1]);
    // (A success clears the last error, which the probe did not print.)
    let one_error = if one > 0 { 0 } else { one_error };
    let (full, _) = program.call("NormalizeString", &[form, at, count, out, 20000]);
    let mut got = format!("= {estimate} {error} one {one} {one_error} full {full}");
    if full > 1 {
        let (short, short_error) = program.call("NormalizeString", &[form, at, count, out, full as u64 - 1]);
        let (exact, exact_error) = program.call("NormalizeString", &[form, at, count, out, full as u64]);
        got += &format!(" short {short} {short_error} exact {exact} {exact_error}");
    }
    assert!(line.ends_with(&got), "{line}: {got} (x64 {})", program.x64);
}

#[test]
fn every_kept_answer_of_windows_is_given_in_both_widths() {
    for x64 in [false, true] {
        let mut program = Program::new(x64);
        for line in ANSWERS.lines() {
            let words: Vec<&str> = line.split(' ').collect();
            match words[0] {
                "norm" => norm(&mut program, line),
                "is" => is(&mut program, line),
                "size" => size(&mut program, line),
                "termsize" => {
                    let (form, count): (u64, usize) = (words[1].parse().unwrap(), words[2].parse().unwrap());
                    let mut text = vec![u16::from(b'a'); count];
                    text.push(0);
                    program.put(program.heap, &text);
                    let (estimate, _) = program.call("NormalizeString", &[form, program.heap, u32::MAX as u64, 0, 0]);
                    assert_eq!(estimate.to_string(), words[4], "{line}");
                }
                "apartby" => {
                    // The buffer so many units past the text's start.
                    let by: i64 = words[1].parse().unwrap();
                    let at = program.heap + 0x100;
                    program.put(at - 0x20, &[u16::from(b'a'); 64]);
                    let (result, error) = program.call("NormalizeString", &[1, at, 4, at.wrapping_add_signed(by * 2), 16]);
                    assert_eq!(format!("apartby {by} = {result} {error}"), line);
                }
                "nullbuffer" => {
                    program.put(program.heap, &units("63,61,66,E9"));
                    let (result, error) = program.call("NormalizeString", &[1, program.heap, 4, 0, 8]);
                    assert_eq!(format!("nullbuffer = {result} {error}"), line);
                }
                // The text's own memory as the buffer, and two units on.
                "same" | "overlap" => {
                    program.put(program.heap, &units("63,61,66,E9,0"));
                    let by = if words[0] == "same" { 0 } else { 4 };
                    let room = if by == 0 { 64 } else { 32 };
                    let (result, error) = program.call("NormalizeString", &[2, program.heap, 4, program.heap + by, room]);
                    assert!(line.starts_with(&format!("{} = {result} {error} ", words[0])), "{line}");
                }
                _ => {}
            }
        }
    }
}
