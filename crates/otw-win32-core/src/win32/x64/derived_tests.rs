#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::Args;
use crate::win32::nt6::testing::{guest_string, Sparse};
use crate::win32::GuestMemory;

/// A 64-bit image above 4 GiB, and its low alias the subsystem reads it at.
const HIGH: u64 = 0x1_4000_0000;
const LOW: u32 = 0x4000_0000;

/// The image at HIGH, the same bytes as its low alias at LOW: a function
/// that reads its argument whole (#2028) and one that still reads it at
/// its low half see the same string.
struct Aliased(Sparse);

impl Aliased {
    fn at(va: u64) -> Option<u32> {
        if (HIGH..HIGH + 0x1000_0000).contains(&va) { Some(LOW + (va - HIGH) as u32) } else { u32::try_from(va).ok() }
    }
}

impl GuestMemory for Aliased {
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
    fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        self.0.read_bytes(Self::at(va)?, len)
    }
    fn write_bytes_at(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        self.0.write_bytes(Self::at(va)?, bytes)
    }
}

fn x64() -> (crate::win32::ApiContext, Aliased) {
    let (ctx, memory) = crate::win32::nt6::testing::x64();
    (ctx, Aliased(memory))
}

fn call(ctx: &crate::win32::ApiContext, memory: &mut Aliased, dll: &str, name: &str, args: &[u64]) -> u64 {
    let args = Args::from_wide(args, true);
    let outcome = crate::win32::x64::call(ctx, memory, dll, &ImportName::ByName(name.into()), &args, 0);
    outcome.unwrap_or_else(|| panic!("{name} not handled")).wide.unwrap_or_else(|| panic!("{name}: no wide result"))
}

/// `text` (as `function` takes it) at `offset` into the image (its low
/// alias, where a function that cuts the address reads it).
fn put(memory: &mut Aliased, function: &str, offset: u32, text: &str) -> u64 {
    memory.write_bytes(LOW + offset, &guest_string(function, text)).unwrap();
    HIGH + u64::from(offset)
}

#[test]
fn a_result_in_an_arguments_buffer_gets_its_high_half_back() {
    // CharNextW(p) - p was about -4 GiB for the foobar2000 installer.
    assert_eq!(whole_result("CharNextW", &[HIGH + 4], u64::from(LOW + 6)), HIGH + 6);
    // (start, current): the step back from the current character.
    assert_eq!(whole_result("CharPrevW", &[HIGH, HIGH + 4], u64::from(LOW + 2)), HIGH + 2);
    assert_eq!(whole_result("CharPrevExA", &[0, HIGH, HIGH + 4, 0], u64::from(LOW + 3)), HIGH + 3);
    // A low half over 2 GiB came back sign-extended.
    let high = 0x1_9000_0000;
    assert_eq!(whole_result("StrChrW", &[high, 0x5C], widen(0x9000_0010)), high + 0x10);
    // A step back across the 4 GiB line of the alias.
    assert_eq!(whole_result("CharPrevA", &[0x1_0000_0000 - 8, 0x1_0000_0002], 0xFFFF_FFFF), 0xFFFF_FFFF);
}

#[test]
fn other_results_stay_as_they_are() {
    // NULL (no match) stays NULL.
    assert_eq!(whole_result("StrChrW", &[HIGH, 0x5C], 0), 0);
    // An argument under 4 GiB needs nothing.
    assert_eq!(whole_result("CharNextW", &[0x5000], 0x5002), 0x5002);
    // A result the function gave back whole already.
    assert_eq!(whole_result("wcschr", &[HIGH, 0x5C], HIGH + 8), HIGH + 8);
    // A function whose result is no pointer into its argument.
    assert_eq!(whole_result("lstrlenW", &[HIGH], 5), 5);
    assert_eq!(whole_result("CharUpperW", &[0x61], 0x41), 0x41, "a character by value");
    assert_eq!(result_buffer("GetTickCount"), None);
}

#[test]
fn user32s_character_steps_in_an_image_above_4_gib_return_its_addresses() {
    let (ctx, mut memory) = x64();
    let wide = put(&mut memory, "CharNextW", 0, "C:\\a");
    assert_eq!(call(&ctx, &mut memory, "USER32.dll", "CharNextW", &[wide + 4]), wide + 6);
    assert_eq!(call(&ctx, &mut memory, "USER32.dll", "CharNextW", &[wide + 8]), wide + 8, "the terminator stays");
    assert_eq!(call(&ctx, &mut memory, "USER32.dll", "CharPrevW", &[wide, wide + 4]), wide + 2);
    assert_eq!(call(&ctx, &mut memory, "USER32.dll", "CharPrevW", &[wide, wide]), wide, "never before the start");
    let narrow = put(&mut memory, "CharNextA", 0x100, "abc");
    assert_eq!(call(&ctx, &mut memory, "USER32.dll", "CharNextA", &[narrow]), narrow + 1);
    assert_eq!(call(&ctx, &mut memory, "USER32.dll", "CharPrevA", &[narrow, narrow + 2]), narrow + 1);
    assert_eq!(call(&ctx, &mut memory, "USER32.dll", "CharNextExA", &[0, narrow, 0]), narrow + 1);
    assert_eq!(call(&ctx, &mut memory, "USER32.dll", "CharPrevExA", &[0, narrow, narrow + 2, 0]), narrow + 1);
    // The string converted in place, given back.
    let upper = put(&mut memory, "CharUpperW", 0x200, "ab");
    assert_eq!(call(&ctx, &mut memory, "USER32.dll", "CharUpperW", &[upper]), upper);
    assert_eq!(memory.read_bytes(LOW + 0x200, 4).unwrap(), guest_string("W", "AB")[..4]);
    let lower = put(&mut memory, "CharLowerA", 0x240, "AB");
    assert_eq!(call(&ctx, &mut memory, "USER32.dll", "CharLowerA", &[lower]), lower);
    // A character by value is a character.
    assert_eq!(call(&ctx, &mut memory, "USER32.dll", "CharUpperW", &[0x61]), 0x41);
}

#[test]
fn kernel32s_string_copies_above_4_gib_return_the_destination() {
    let (ctx, mut memory) = x64();
    let source = put(&mut memory, "lstrcpyW", 0x300, "xy");
    let target = HIGH + 0x400;
    assert_eq!(call(&ctx, &mut memory, "KERNEL32.dll", "lstrcpyW", &[target, source]), target);
    assert_eq!(call(&ctx, &mut memory, "KERNEL32.dll", "lstrcatW", &[target, source]), target);
    assert_eq!(call(&ctx, &mut memory, "KERNEL32.dll", "lstrcpynW", &[target, source, 2]), target);
    let source = put(&mut memory, "lstrcpyA", 0x500, "xy");
    let target = HIGH + 0x600;
    assert_eq!(call(&ctx, &mut memory, "KERNEL32.dll", "lstrcpyA", &[target, source]), target);
    assert_eq!(call(&ctx, &mut memory, "KERNEL32.dll", "lstrcatA", &[target, source]), target);
    assert_eq!(call(&ctx, &mut memory, "KERNEL32.dll", "lstrcpynA", &[target, source, 2]), target);
    assert_eq!(memory.read_bytes(LOW + 0x600, 2).unwrap(), b"x\0");
}

#[test]
fn shlwapis_searches_and_paths_above_4_gib_return_addresses_in_the_argument() {
    let (ctx, mut memory) = x64();
    let path = put(&mut memory, "PathFindFileNameW", 0x700, "C:\\dir\\file.txt");
    assert_eq!(call(&ctx, &mut memory, "SHLWAPI.dll", "PathFindFileNameW", &[path]), path + 14);
    assert_eq!(call(&ctx, &mut memory, "SHLWAPI.dll", "PathFindExtensionW", &[path]), path + 22);
    // (StrChrW and StrRChrW read the string whole and answer whole
    // addresses themselves, #2007: `nt::high_tests`.)
    let needle = put(&mut memory, "StrStrW", 0x800, "file");
    assert_eq!(call(&ctx, &mut memory, "SHLWAPI.dll", "StrStrW", &[path, needle]), path + 14);
    let needle = put(&mut memory, "StrStrIW", 0x840, "FILE");
    assert_eq!(call(&ctx, &mut memory, "SHLWAPI.dll", "StrStrIW", &[path, needle]), path + 14);
    // The terminator after the backslash it added.
    let dir = put(&mut memory, "PathAddBackslashW", 0x900, "C:\\dir");
    let mut room = guest_string("W", "C:\\dir");
    room.resize(64, 0);
    memory.write_bytes(LOW + 0x900, &room).unwrap();
    assert_eq!(call(&ctx, &mut memory, "SHLWAPI.dll", "PathAddBackslashW", &[dir]), dir + 14);
    // The destination.
    let (first, second) = (put(&mut memory, "PathCombineW", 0xA00, "C:\\a"), put(&mut memory, "PathCombineW", 0xA40, "b"));
    let target = HIGH + 0xB00;
    assert_eq!(call(&ctx, &mut memory, "SHLWAPI.dll", "PathCombineW", &[target, first, second]), target);
}
