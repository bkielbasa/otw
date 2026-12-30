//! wsprintfW's values past the fourth stack word (#2958): Notepad4's status
//! bar passes ten values after its format, and the thunk reads as many
//! argument words as the import's count says. With a count of 8 the last
//! four were zero, and "(null)" was printed for them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory};

const HEAP: u64 = 0x8_0000_0000;

fn units(text: &str) -> Vec<u8> {
    text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

/// wsprintfW as a thunk calls it: the count's words, zero past the ones
/// the caller pushed.
fn call_wsprintf_w(ctx: &ApiContext, m: &mut High, x64: bool, words: &[u64]) -> u64 {
    let count = crate::win32::xp_user::arg_count("wsprintfW").expect("wsprintfW has a count");
    let mut args = words.to_vec();
    args.resize(count, 0);
    let name = ImportName::ByName("wsprintfW".into());
    let outcome = SystemCalls::call(ctx, m, "USER32.dll", &name, &Args::new(args, x64), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("wsprintfW not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

#[test]
fn wsprintfw_reads_all_ten_values_of_the_status_bar_format_64_bit() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let format = HEAP + 0x200;
    m.write_bytes_at(format, &units("Ln %d / %d \nCol %d / %d \nCh %d / %d \nSel %d / %d \nSelLn %d \nFnd %d ")).unwrap();
    let values: Vec<u64> = (1..=10).collect();
    let expected = "Ln 1 / 2 \nCol 3 / 4 \nCh 5 / 6 \nSel 7 / 8 \nSelLn 9 \nFnd 10 ";
    let out = HEAP + 0x100;
    let mut words = vec![out, format];
    words.extend_from_slice(&values);
    let written = call_wsprintf_w(&ctx, &mut m, true, &words);
    assert_eq!(written, (expected.len()) as u64);
    assert_eq!(m.read_bytes_at(out, expected.len() * 2), Some(units(expected)[..expected.len() * 2].to_vec()));
}

#[test]
fn wsprintfw_reads_all_ten_values_of_the_status_bar_format_32_bit() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = false;
    let mut m = High::new();
    let format = 0x2200;
    m.write_bytes_at(format, &units("%d %d %d %d %d %d %d %d %d %d")).unwrap();
    let values: Vec<u64> = (1..=10).collect();
    let expected = "1 2 3 4 5 6 7 8 9 10";
    let out = 0x2100;
    let mut words = vec![out, format];
    words.extend_from_slice(&values);
    let written = call_wsprintf_w(&ctx, &mut m, false, &words);
    assert_eq!(written, expected.len() as u64);
    assert_eq!(m.read_bytes_at(out, expected.len() * 2), Some(units(expected)[..expected.len() * 2].to_vec()));
}

#[test]
fn the_count_covers_the_buffer_the_format_and_the_sixteen_values() {
    // (wsprintfA's count, the same bound, so the two cannot drift apart.)
    assert_eq!(crate::win32::xp_user::arg_count("wsprintfW"), Some(2 + crate::win32::controls::WSPRINTF_VALUES));
}
