//! The measured testdata/shl2264-url-windows.txt (#2264, #2477) replayed
//! through the A and W functions of a 32-bit and a 64-bit program, their
//! buffers, and the same calls with everything above 4 GiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::nt6::{file_url::tests_units as units, testing::{High, Sparse}};
use crate::win32::registry;

const MEASURED: &str = include_str!("../testdata/shl2264-url-windows.txt");
const KEPT: &str = "kept";
const TEXT: u64 = 0x1_0000;
const OTHER: u64 = 0x2_0000;
const OUT: u64 = 0x3_0000;
const LENGTH: u64 = 0x4_0000;
const POINTER: u64 = 0x8000_4003;

/// A program, 32-bit or 64-bit, whose memory for the test starts at `base`.
struct Program<M> {
    ctx: ApiContext,
    memory: M,
    base: u64,
}

fn program<M: GuestMemory>(memory: M, base: u64) -> Program<M> {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = memory.ptr_size() == 8;
    ctx.shared.borrow_mut().needs_nt = true;
    Program { ctx, memory, base }
}

fn programs() -> [Program<Sparse>; 2] {
    [4, 8].map(|size| program(Sparse::new(size), 0))
}

impl<M: GuestMemory> Program<M> {
    /// The function's answer; what it is of `eax` alone when that is all.
    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        let args = if self.memory.ptr_size() == 8 { Args::new(args.to_vec(), true) } else { Args::narrow(&args.iter().map(|&a| a as u32).collect::<Vec<_>>()) };
        let outcome = SystemCalls::call(&self.ctx, &mut self.memory, "SHLWAPI.dll", &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name} not handled"));
        if self.memory.ptr_size() == 8 { outcome.wide.unwrap_or(outcome.value.into()) } else { outcome.value.into() }
    }

    fn int(&mut self, name: &str, args: &[u64]) -> i32 {
        self.call(name, args) as u32 as i32
    }

    /// `text` at `at`; false when the A function's code page lacks some.
    fn put(&mut self, at: u64, text: &[u16], wide: bool) -> bool {
        let bytes = unicode::wide_to_cp(unicode::ACP, text);
        if wide {
            unicode::write_wide_at(&mut self.memory, self.base + at, text, true);
        } else {
            self.memory.write_bytes_at(self.base + at, &[bytes.as_slice(), &[0]].concat()).unwrap();
        }
        wide || unicode::cp_to_wide(unicode::ACP, &bytes) == text
    }

    fn text(&mut self, at: u64, wide: bool) -> String {
        let units = url_calls::read(&mut self.memory, self.base + at, wide);
        if wide { String::from_utf16_lossy(&units) } else { String::from_utf16_lossy(&unicode::cp_to_wide(unicode::ACP, &units.iter().map(|&u| u as u8).collect::<Vec<_>>())) }
    }

    /// ParseURL of the text at TEXT, as the kept lines have it.
    fn parsed(&mut self, wide: bool) -> String {
        let x64 = self.memory.ptr_size() == 8;
        let at = self.base + OUT;
        self.memory.write_bytes_at(at, &[0x5A; 48]).unwrap();
        self.memory.write_u32_at(at, if x64 { 40 } else { 24 }).unwrap();
        let hr = self.call(if wide { "ParseURLW" } else { "ParseURLA" }, &[self.base + TEXT, at]) as u32;
        let fields = if x64 { [8, 16, 24, 32, 36] } else { [4, 8, 12, 16, 20] };
        let [scheme, suffix] = [fields[0], fields[2]].map(|field| self.memory.read_ptr_at(at + field).unwrap());
        let [scheme_size, suffix_size, number] = [fields[1], fields[3], fields[4]].map(|field| self.memory.read_u32_at(at + field).unwrap());
        if hr != 0 {
            assert_eq!((hr, scheme, scheme_size, suffix, suffix_size, number), (0x8004_1001, 0, 0, 0, 0, 0));
            return "-".into();
        }
        let index = |pointer: u64| (pointer - self.base - TEXT) / if wide { 2 } else { 1 };
        format!("{},{scheme_size} {},{suffix_size} {number}", index(scheme), index(suffix))
    }

    /// UrlApplyScheme of the text at TEXT: None for S_FALSE.
    fn applied(&mut self, flags: u32, wide: bool) -> Option<String> {
        self.put(OUT, &wide_text(KEPT), wide);
        self.memory.write_u32_at(self.base + LENGTH, 3000).unwrap();
        let args = [self.base + TEXT, self.base + OUT, self.base + LENGTH, flags.into()];
        let hr = self.call(if wide { "UrlApplySchemeW" } else { "UrlApplySchemeA" }, &args);
        let (text, length) = (self.text(OUT, wide), self.memory.read_u32_at(self.base + LENGTH).unwrap());
        if hr == 1 {
            assert_eq!((text.as_str(), length), (KEPT, 3000), "left alone");
            return None;
        }
        assert_eq!((hr, length as usize), (0, text.encode_utf16().count()));
        Some(text)
    }

    /// UrlFixupW of the text at TEXT into `room` characters.
    fn fixed(&mut self, room: u64) -> (u64, String) {
        self.put(OUT, &wide_text(KEPT), true);
        let hr = self.call("UrlFixupW", &[self.base + TEXT, self.base + OUT, room]);
        (hr, self.text(OUT, true))
    }
}

fn wide_text(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// The lines of a kind: what is asked and, after the ` | `, the answer.
fn lines(kind: &str) -> Vec<(&'static str, &'static str)> {
    let lines: Vec<_> = MEASURED.lines().filter_map(|line| line.strip_prefix(kind)?.strip_prefix(' ')).map(|line| line.split_once(" | ").unwrap_or((line, ""))).collect();
    assert!(!lines.is_empty(), "{kind}");
    lines
}

/// The two texts of `"A" "B"`.
fn pair(text: &str) -> [Vec<u16>; 2] {
    let (a, b) = text.split_once("\" \"").unwrap();
    [units(&format!("{a}\"")), units(&format!("\"{b}"))]
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02X}")).collect()
}

#[test]
fn every_measured_url_is_taken_apart_as_on_windows() {
    let lines = lines("parse");
    assert_eq!(lines.len(), 58);
    for p in &mut programs() {
        for (url, expected) in &lines {
            for wide in [true, false] {
                // (An A function's text may be another: as long, though.)
                p.put(TEXT, &units(url), wide);
                assert_eq!(p.parsed(wide), *expected, "{url} {wide}");
            }
        }
    }
}

#[test]
fn parse_url_takes_its_own_size_only() {
    for p in &mut programs() {
        let size = if p.memory.ptr_size() == 8 { 40 } else { 24 };
        for name in ["ParseURLA", "ParseURLW"] {
            p.put(TEXT, &wide_text("http://a"), name == "ParseURLW");
            for wrong in [0, size - 4, size + 4] {
                p.memory.write_u32_at(OUT, wrong).unwrap();
                assert_eq!(p.call(name, &[TEXT, OUT]), E_INVALIDARG, "{name} {wrong}");
            }
            p.memory.write_u32_at(OUT, size).unwrap();
            assert_eq!(p.call(name, &[0, OUT]), E_INVALIDARG);
            assert_eq!(p.call(name, &[TEXT, 0]), E_INVALIDARG);
            assert_eq!(p.call(name, &[TEXT, OUT]), S_OK);
        }
    }
}

/// Programs import ParseURL by number.
#[test]
fn parse_url_is_ordinals_1_and_2() {
    let p = &mut programs()[1];
    p.put(TEXT, &wide_text("http://a"), true);
    p.memory.write_u32_at(OUT, 40).unwrap();
    let args = Args::new(vec![TEXT, OUT], true);
    let mut by_number = |ordinal| SystemCalls::call(&p.ctx, &mut p.memory, "SHLWAPI.dll", &ImportName::Ordinal(ordinal), &args, 0).map(|outcome| outcome.value);
    assert_eq!([by_number(1), by_number(2)], [Some(0x8004_1001), Some(0)], "A reads `h` alone");
}

#[test]
fn every_measured_fragment_and_kind_is_as_on_windows() {
    let lines = lines("about");
    assert_eq!(lines.len(), 30);
    for p in &mut programs() {
        for (url, expected) in &lines {
            for (wide, suffix, unit) in [(true, 'W', 2), (false, 'A', 1)] {
                p.put(TEXT, &units(url), wide);
                let at = p.call(&format!("UrlGetLocation{suffix}"), &[TEXT]);
                let at = if at == 0 { -1 } else { ((at - TEXT) / unit) as i64 };
                let [opaque, no_history] = ["UrlIsOpaque", "UrlIsNoHistory"].map(|name| p.int(&format!("{name}{suffix}"), &[TEXT]));
                assert_eq!(format!("{at} {opaque} {no_history}"), *expected, "{url} {suffix}");
            }
        }
        for name in ["UrlGetLocation", "UrlIsOpaque", "UrlIsNoHistory"] {
            for suffix in ["A", "W"] {
                assert_eq!(p.call(&format!("{name}{suffix}"), &[0]), 0, "{name}{suffix} of NULL");
            }
        }
    }
}

#[test]
fn every_measured_pair_of_urls_compares_as_on_windows() {
    let lines = lines("compare");
    assert_eq!(lines.len(), 34);
    for p in &mut programs() {
        for (urls, expected) in &lines {
            let [a, b] = pair(urls);
            for (wide, name) in [(true, "UrlCompareW"), (false, "UrlCompareA")] {
                p.put(TEXT, &a, wide);
                p.put(OTHER, &b, wide);
                let got = [0, 1].map(|ignore| p.int(name, &[TEXT, OTHER, ignore]).to_string());
                assert_eq!(got.join(" "), *expected, "{name} {urls}");
            }
        }
        p.put(TEXT, &wide_text("a"), true);
        let nulls = [[0, TEXT], [TEXT, 0], [0, 0]];
        assert_eq!(nulls.map(|[a, b]| p.int("UrlCompareW", &[a, b, 0])), [-2; 3]);
        assert_eq!(nulls.map(|[a, b]| p.int("UrlCompareA", &[a, b, 0])), [-1, 1, 0]);
    }
}

#[test]
fn every_measured_text_gets_its_scheme_as_on_windows() {
    let lines = lines("apply");
    assert_eq!(lines.len(), 26);
    for p in &mut programs() {
        for (text, answers) in &lines {
            // FLAGS "RESULT", and the next.
            let mut expected = std::collections::BTreeMap::new();
            let mut rest = *answers;
            while let Some((flags, more)) = rest.split_once(" \"") {
                let (result, more) = more.split_once("\" ").unwrap_or((more.trim_end_matches('"'), ""));
                for flag in flags.split(',') {
                    expected.insert(u32::from_str_radix(flag, 16).unwrap(), String::from_utf16_lossy(&units(&format!("\"{result}\""))));
                }
                rest = more;
            }
            for flags in (0..=10).chain([15]) {
                for wide in [true, false] {
                    p.put(TEXT, &units(text), wide);
                    assert_eq!(p.applied(flags, wide).as_ref(), expected.get(&flags), "{text} {flags:x} {wide}");
                }
            }
        }
    }
}

#[test]
fn apply_scheme_says_how_long_a_buffer_it_needs() {
    for p in &mut programs() {
        for (wide, name) in [(true, "UrlApplySchemeW"), (false, "UrlApplySchemeA")] {
            let mut with = |text: &str, room: u32, flags: u64, missing: usize| {
                p.put(TEXT, &wide_text(text), wide);
                p.put(OUT, &wide_text(KEPT), wide);
                p.memory.write_u32_at(LENGTH, room).unwrap();
                let mut args = [TEXT, OUT, LENGTH, flags];
                if missing < 3 {
                    args[missing] = 0;
                }
                let hr = p.call(name, &args);
                assert_eq!(p.text(OUT, wide), KEPT, "{name} {text}: untouched");
                (hr, p.memory.read_u32_at(LENGTH).unwrap())
            };
            assert_eq!(with("www.a.com", 13, 2, 9), (POINTER, 17));
            assert_eq!(with("C:\\a", 3, 4, 9), (POINTER, 13));
            assert_eq!(with("", 1, 1, 9), (POINTER, 8));
            assert_eq!(with("www.a.com", 0, 2, 9), (E_INVALIDARG, 0));
            assert_eq!(with("http://a", 3, 2, 9), (S_FALSE, 3), "nothing to add, nothing to need");
            for missing in 0..3 {
                assert_eq!(with("www.a.com", 3000, 2, missing), (E_INVALIDARG, 3000), "{missing}");
            }
        }
    }
}

#[test]
fn every_measured_url_is_put_right_as_on_windows() {
    let lines = lines("fixup");
    let mut count = 0;
    let p = &mut programs()[1];
    for word in lines.iter().flat_map(|(line, _)| line.split(' ')) {
        let (given, expected) = word.split_once('>').map_or((word, (1, KEPT)), |(given, right)| (given, (0, right)));
        p.put(TEXT, &wide_text(given), true);
        let (hr, text) = p.fixed(400);
        assert_eq!((hr, text.as_str()), expected, "{given}");
        count += 1;
    }
    assert_eq!(count, 132);
}

/// What does not fit is cut, and the `//` whole.
#[test]
fn a_url_put_right_is_cut_to_the_buffer() {
    for p in &mut programs() {
        p.put(TEXT, &wide_text("http:/a"), true);
        for (line, _) in lines("room") {
            let (room, expected) = line.split_once(' ').unwrap();
            assert_eq!(p.fixed(room.parse().unwrap()), (0, expected.to_string()), "{room}");
        }
    }
}

/// `svn` is none of Windows' own; a machine with a program for it has it,
/// and then it is no misspelling (measured on one and one without).
#[test]
fn a_registered_protocol_is_not_misspelt() {
    // Twice: what a run registers is not there for the next one, as it was
    // on a drive C: kept between runs or shared with other tests (#2565).
    for _ in 0..2 {
        let _drive = crate::win32::crt::TestDir::drive("url-misspelt");
        let p = &mut programs()[0];
        p.put(TEXT, &wide_text("htp2264://a"), true);
        assert_eq!(p.fixed(400).0, 1);
        p.put(TEXT, &wide_text("httq:a"), true);
        assert_eq!(p.fixed(400), (0, "http://a".into()));
        let hkcu = p.ctx.shared.borrow().token.hkcu().join("\\");
        registry::set_string(&format!("{hkcu}\\Software\\Classes\\httq"), "URL Protocol", b"");
        assert_eq!(p.fixed(400), (0, "httq:a".into()));
    }
}

#[test]
fn hashes_are_those_of_windows() {
    let data: Vec<u8> = (0..256u32).map(|i| (i * 7 + 3) as u8).collect();
    for p in &mut programs() {
        p.memory.write_bytes_at(TEXT, &data).unwrap();
        for (line, _) in lines("hash") {
            let [count, size, expected]: [&str; 3] = line.split(' ').collect::<Vec<_>>().try_into().unwrap();
            let (count, size) = (count.parse().unwrap(), size.parse::<usize>().unwrap());
            p.memory.write_bytes_at(OUT, &[0xEE; 20]).unwrap();
            assert_eq!(p.call("HashData", &[TEXT, count, OUT, size as u64]), S_OK);
            assert_eq!(hex(&p.memory.read_bytes_at(OUT, size).unwrap()), expected, "{line}");
            assert_eq!(p.memory.read_bytes_at(OUT + size as u64, 1), Some(vec![0xEE]), "no further");
        }
        assert_eq!(p.call("HashData", &[0, 1, OUT, 1]), E_INVALIDARG);
        assert_eq!(p.call("HashData", &[TEXT, 1, 0, 1]), E_INVALIDARG);
        assert_eq!(p.call("HashData", &[TEXT, 1, OUT, 0]), S_OK);
        for (line, _) in lines("urlhash") {
            let (url, expected) = line.rsplit_once(' ').unwrap();
            for (wide, name) in [(true, "UrlHashW"), (false, "UrlHashA")] {
                p.put(TEXT, &units(url), wide);
                assert_eq!(p.call(name, &[TEXT, OUT, 8]), S_OK);
                assert_eq!(hex(&p.memory.read_bytes_at(OUT, 8).unwrap()), expected, "{name} {url}");
                assert_eq!([p.call(name, &[0, OUT, 8]), p.call(name, &[TEXT, 0, 8])], [E_INVALIDARG; 2]);
            }
        }
        p.memory.write_bytes_at(TEXT, &data).unwrap();
    }
    // More than 256 start again (`hash 1 to 260`).
    let long = hash(&data[..1], 260);
    assert_eq!((hex(&long[..4]), hex(&long[256..])), ("196E0E01".into(), "196E0E01".into()));
}

/// Everything above 4 GiB, at addresses whose low half is that of nothing.
#[test]
fn everything_may_be_above_4_gib() {
    let mut p = program(High::new(), 0x8_0000_0000);
    let base = p.base;
    for (wide, suffix, unit) in [(true, 'W', 2), (false, 'A', 1)] {
        p.put(TEXT, &wide_text("http://a/b#c"), wide);
        p.put(OTHER, &wide_text("http://a/b#c/"), wide);
        assert_eq!(p.parsed(wide), "0,4 5,7 2");
        assert_eq!(p.call(&format!("UrlGetLocation{suffix}"), &[base + TEXT]), base + TEXT + 10 * unit);
        assert_eq!(p.int(&format!("UrlIsOpaque{suffix}"), &[base + TEXT]), 0);
        assert_eq!(p.int(&format!("UrlCompare{suffix}"), &[base + TEXT, base + OTHER, 1]), 0);
        assert_eq!(p.applied(9, wide).as_deref(), Some("http://http://a/b#c"));
        p.put(TEXT, &wide_text("mk:a"), wide);
        assert_eq!(p.int(&format!("UrlIsNoHistory{suffix}"), &[base + TEXT]), 4);
        p.put(TEXT, &wide_text("a"), wide);
        assert_eq!(p.call(&format!("UrlHash{suffix}"), &[base + TEXT, base + OUT, 8]), S_OK);
        assert_eq!(hex(&p.memory.read_bytes_at(base + OUT, 8).unwrap()), "DA66F0FF6A52C99E");
    }
    p.put(TEXT, &wide_text("htpp:/a"), true);
    assert_eq!(p.fixed(400), (0, "http://a".into()));
    p.memory.write_bytes_at(base + TEXT, &[3]).unwrap();
    assert_eq!(p.call("HashData", &[base + TEXT, 1, base + OUT, 1]), S_OK);
    assert_eq!(p.memory.read_bytes_at(base + OUT, 1), Some(vec![0x19]));
    for at in [TEXT, OTHER, OUT, LENGTH] {
        assert!((0..0x100).all(|i| !p.memory.low.memory.0.contains_key(&(at as u32 + i))), "{at:x}: nothing at the low half");
    }
}
