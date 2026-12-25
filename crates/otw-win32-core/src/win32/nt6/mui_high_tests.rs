//! The UI language lists take a 64-bit program's pointers whole (#2028):
//! Set*PreferredUILanguages read the list and wrote the count at their
//! low halves, and the Get functions wrote the count, the size and the
//! list there (a list at an address whose low half is 0 was none). Every
//! pointer is at 0x8_0000_0000 or above; nothing lands in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::nt6::testing::High;

const HEAP: u64 = 0x8_0000_0000;

fn run(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = crate::win32::nt6::call(ctx, m, name, args).unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

fn list(text: &[&str]) -> Vec<u8> {
    let mut units: Vec<u16> = Vec::new();
    for entry in text {
        units.extend(entry.encode_utf16());
        units.push(0);
    }
    units.push(0);
    units.iter().flat_map(|u| u.to_le_bytes()).collect()
}

fn read_list(m: &mut High, at: u64, units: usize) -> Vec<u8> {
    m.read_bytes_at(at, units * 2).unwrap()
}

#[test]
fn preferred_languages_are_set_and_given_whole() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let languages = HEAP;
    m.write_bytes_at(languages, &list(&["de-DE", "fr-FR"])).unwrap();
    let count = HEAP + 0x100;
    for name in ["SetThreadPreferredUILanguages", "SetProcessPreferredUILanguages"] {
        m.write_u64_at(count, u64::MAX).unwrap();
        assert_eq!(run(&ctx, &mut m, name, &[u64::from(MUI_LANGUAGE_NAME), languages, count]), 1, "{name}");
        assert_eq!(m.read_u64_at(count), Some(0xFFFF_FFFF_0000_0002), "{name}: a ULONG, 4 bytes");
    }
    let (buffer, size) = (HEAP + 0x200, HEAP + 0x300);
    let flags = u64::from(MUI_LANGUAGE_NAME | MUI_THREAD_LANGUAGES);
    m.write_u32_at(size, 64).unwrap();
    assert_eq!(run(&ctx, &mut m, "GetThreadPreferredUILanguages", &[flags, count, buffer, size]), 1);
    assert_eq!(m.read_u32_at(count), Some(2));
    assert_eq!(m.read_u32_at(size), Some(13));
    assert_eq!(read_list(&mut m, buffer, 13), list(&["de-DE", "fr-FR"]));
    m.write_u32_at(size, 64).unwrap();
    assert_eq!(run(&ctx, &mut m, "GetProcessPreferredUILanguages", &[u64::from(MUI_LANGUAGE_NAME), count, buffer, size]), 1);
    assert_eq!(read_list(&mut m, buffer, 13), list(&["de-DE", "fr-FR"]));
    for name in ["GetUserPreferredUILanguages", "GetSystemPreferredUILanguages"] {
        m.write_u32_at(size, 64).unwrap();
        assert_eq!(run(&ctx, &mut m, name, &[u64::from(MUI_LANGUAGE_NAME), count, buffer, size]), 1, "{name}");
        assert_eq!((m.read_u32_at(count), m.read_u32_at(size)), (Some(1), Some(7)), "{name}");
        assert_eq!(read_list(&mut m, buffer, 7), list(&["en-US"]), "{name}");
    }
    // Too small a buffer: the size needed, the buffer emptied whole.
    m.write_u32_at(size, 2).unwrap();
    assert_eq!(run(&ctx, &mut m, "GetUserPreferredUILanguages", &[u64::from(MUI_LANGUAGE_NAME), count, buffer, size]), 0);
    assert_eq!(m.read_u32_at(buffer), Some(0));
    low_half_untouched(&m);
}
