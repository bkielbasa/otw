//! GetCPInfoExW and GetCPInfoExA against what Windows answered: the
//! probe's code page lines (crtlocale.c's `mui` round, run 51506597992,
//! testdata/mui1850-windows.txt) replayed in a 32-bit and a 64-bit
//! process through the system call interface.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::{x64, x86, Sparse};
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("testdata/mui1850-windows.txt");
const INFO: u32 = 0x1000;
/// The code pages Windows has and OTW does not (it converts none of
/// them): the Macintosh one (CP_MACCP, 10000) and UTF-7.
const NOT_OTWS: &[&str] = &["2", "10000", "65000"];

fn call(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u64]) -> (u32, u32) {
    let x64 = ctx.shared.borrow().x64;
    // SetLastError(0) as the probe's (a 64-bit thread's is in its TEB).
    let reset = ImportName::ByName("SetLastError".into());
    SystemCalls::call(ctx, memory, "KERNEL32.dll", &reset, &Args::from_wide(&[0], x64), 0).unwrap();
    let import = ImportName::ByName(name.into());
    let value = SystemCalls::call(ctx, memory, "KERNEL32.dll", &import, &Args::from_wide(args, x64), 0).unwrap().value;
    (value, ctx.shared.borrow().last_error)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// One `GetCPInfoEx* cp=N` line in the probe's words.
fn answer(ctx: &ApiContext, memory: &mut Sparse, function: &str, code_page: u64) -> String {
    let wide = function.ends_with('W');
    memory.write_bytes(INFO, &[0xCC; 544]).unwrap();
    let (value, error) = call(ctx, memory, function, &[code_page, 0, u64::from(INFO)]);
    let mut text = format!("ret={value} err={error}");
    if value == 0 {
        return text;
    }
    let bytes = memory.read_bytes(INFO, 544).unwrap();
    let u32_at = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    text += &format!(" max={}", u32_at(0));
    if wide {
        text += &format!(" default={} lead={}", hex(&bytes[4..6]), hex(&bytes[6..18]));
    }
    let name = crate::win32::nt6::read_text(memory, INFO + super::NAME_OFFSET, wide);
    text += &format!(" udefault={:04x} cp={} name=[{name}]", u16::from_le_bytes([bytes[18], bytes[19]]), u32_at(20));
    if wide {
        let after = 24 + 2 * name.len();
        text += &format!(" after={:04x},{:04x}", u16::from_le_bytes([bytes[after], bytes[after + 1]]), u16::from_le_bytes([bytes[after + 2], bytes[after + 3]]));
    }
    text
}

fn replay(make: fn() -> (ApiContext, Sparse)) {
    let (ctx, mut memory) = make();
    let mut lines = 0;
    for line in WINDOWS.lines().skip_while(|line| !line.starts_with("# code pages")).take_while(|line| !line.starts_with("# windows")) {
        let Some((call_text, expected)) = line.split_once(" => ") else { continue };
        let (function, inputs) = call_text.split_once(' ').unwrap();
        let Some(code_page) = inputs.strip_prefix("cp=").filter(|cp| !cp.contains(' ')) else { continue };
        let got = answer(&ctx, &mut memory, function, code_page.parse().unwrap());
        if NOT_OTWS.contains(&code_page) {
            assert_eq!(got, "ret=0 err=87", "{call_text}: OTW has no such code page");
            continue;
        }
        assert_eq!(got, expected, "{call_text}");
        lines += 1;
    }
    assert!(lines >= 36, "{lines} lines replayed");
    // Flags are reserved; a structure is needed.
    assert!(WINDOWS.contains("GetCPInfoExW cp=1252 flags=1 => ret=0 err=1004"));
    assert_eq!(call(&ctx, &mut memory, "GetCPInfoExW", &[1252, 1, u64::from(INFO)]), (0, 1004));
    assert!(WINDOWS.contains("GetCPInfoExW cp=1252 info=null => ret=0 err=87"));
    assert_eq!(call(&ctx, &mut memory, "GetCPInfoExW", &[1252, 0, 0]), (0, 87));
    // The structures' sizes: the name of MAX_PATH units after 24 bytes.
    assert!(WINDOWS.contains("sizeof CPINFOEXW=544 CPINFOEXA=284"));
    assert_eq!(super::NAME_OFFSET + 260 * 2, 544);
}

#[test]
fn a_32_bit_programs_code_page_information_is_as_on_windows() {
    replay(x86);
}

#[test]
fn a_64_bit_programs_code_page_information_is_as_on_windows() {
    replay(x64);
}
