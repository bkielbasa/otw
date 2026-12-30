//! RPCRT4's small UUID functions against what Windows answered
//! `uuid2927.c` (`testdata/uuid2927-windows.txt`, #2927), with the UUIDs,
//! the strings and the statuses below and above 4 GiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::nt6::testing::High;

const WINDOWS: &str = include_str!("testdata/uuid2927-windows.txt");

struct Calls {
    ctx: ApiContext,
    m: High,
    base: u64,
}

impl Calls {
    fn call(&mut self, name: &str, whole: &[u64]) -> i32 {
        let narrow: Vec<u32> = whole.iter().map(|&value| value as u32).collect();
        let (ctx, m) = (&self.ctx, &mut self.m);
        crate::win32::x64::as_call(ctx, whole, || crate::win32::rpcrt4::dispatch(ctx, m, name, &narrow)).unwrap_or_else(|| panic!("{name} not handled")).value as i32
    }

    /// A call whose last argument is the status: what it answered and that.
    fn status(&mut self, name: &str, uuids: &[u64]) -> (i32, u32) {
        let at = self.base + 0x800;
        self.m.write_u32_at(at, 0x7777).unwrap();
        let answer = self.call(name, &[uuids, &[at]].concat());
        (answer, self.m.read_u32_at(at).unwrap())
    }

    fn hex(&mut self, at: u64) -> String {
        self.m.read_bytes_at(at, 16).unwrap().iter().map(|b| format!("{b:02x}")).collect()
    }

    fn compare(&mut self, a: &[u8; 16], b: &[u8; 16]) -> i32 {
        let (at, bt) = (self.base + 0x400, self.base + 0x420);
        self.m.write_bytes_at(at, a).unwrap();
        self.m.write_bytes_at(bt, b).unwrap();
        self.status("UuidCompare", &[at, bt]).0
    }

    fn from(&mut self, letter: char, text: Option<&str>) -> String {
        let (at, out) = (self.base + 0x500, self.base + 0x600);
        if let Some(text) = text {
            let bytes: Vec<u8> = match letter {
                'W' => text.bytes().chain([0]).flat_map(|b| [b, 0]).collect(),
                _ => text.bytes().chain([0]).collect(),
            };
            self.m.write_bytes_at(at, &bytes).unwrap();
        }
        self.m.write_bytes_at(out, &[0xCC; 16]).unwrap();
        let status = self.call(&format!("UuidFromString{letter}"), &[if text.is_some() { at } else { 0 }, out]);
        format!("{status} {}", self.hex(out))
    }
}

fn one(i: usize, value: u8) -> [u8; 16] {
    let mut uuid = [0; 16];
    uuid[i] = value;
    uuid
}

#[test]
fn uuids_are_compared_and_read_as_on_windows() {
    for base in [0x1_0000u64, 0x8_0000_0000] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        let mut c = Calls { ctx, m: High::new(), base };
        let (nil, other, same) = (base, base + 0x20, base + 0x40);
        let mut lines = Vec::new();
        c.m.write_bytes_at(nil, &[0xCC; 16]).unwrap();
        let status = c.call("UuidCreateNil", &[nil]);
        lines.push(format!("create nil: {status} {}", c.hex(nil)));
        c.m.write_bytes_at(other, &one(15, 1)).unwrap();
        c.m.write_bytes_at(same, &one(15, 1)).unwrap();
        for (what, name, uuids) in [
            ("is nil, nil", "UuidIsNil", vec![nil]),
            ("is nil, last byte 1", "UuidIsNil", vec![other]),
            ("is nil, NULL", "UuidIsNil", vec![0]),
            ("equal, same", "UuidEqual", vec![other, same]),
            ("equal, other", "UuidEqual", vec![other, nil]),
            ("equal, NULL and nil", "UuidEqual", vec![0, nil]),
            ("equal, other and NULL", "UuidEqual", vec![other, 0]),
            ("equal, NULL and NULL", "UuidEqual", vec![0, 0]),
            ("compare, same", "UuidCompare", vec![other, same]),
            ("compare, NULL and nil", "UuidCompare", vec![0, nil]),
            ("compare, NULL and other", "UuidCompare", vec![0, other]),
            ("compare, other and NULL", "UuidCompare", vec![other, 0]),
            ("compare, NULL and NULL", "UuidCompare", vec![0, 0]),
        ] {
            let (answer, status) = c.status(name, &uuids);
            lines.push(format!("{what}: {answer} status {status}"));
        }
        for i in 0..16 {
            let (up, down) = (c.compare(&one(i, 1), &[0; 16]), c.compare(&[0; 16], &one(i, 1)));
            lines.push(format!("compare byte {i}: 1 to 0 {up}, 0 to 1 {down}, 80 to 7f {}", c.compare(&one(i, 0x80), &one(i, 0x7F))));
        }
        for i in 0..15 {
            lines.push(format!("compare byte {i} to {}: {}", i + 1, c.compare(&one(i, 1), &one(i + 1, 1))));
        }
        // The strings are the probe's own, from its lines.
        for line in WINDOWS.lines().filter_map(|line| line.strip_prefix("from ")) {
            let letter = line.chars().next().unwrap();
            let text = line.split_once('[').and_then(|(_, rest)| rest.rsplit_once(']')).map(|(text, _)| text);
            let what = text.map_or("NULL".to_string(), |text| format!("[{text}]"));
            lines.push(format!("from {letter} {what}: {}", c.from(letter, text)));
        }
        let windows: Vec<&str> = WINDOWS.lines().filter(|line| !line.starts_with('#')).collect();
        assert_eq!(windows.len(), 71);
        assert_eq!(lines, windows, "at {base:#x}");
    }
}

/// A character that is not ASCII, whose low byte is a digit's, is none.
#[test]
fn a_wide_character_is_no_digit_by_its_low_byte() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut c = Calls { ctx, m: High::new(), base: 0x1_0000 };
    let mut text: Vec<u8> = "12345678-9abc-def0-1234-56789abcdef0\0".bytes().flat_map(|b| [b, 0]).collect();
    text[1] = 1;
    c.m.write_bytes_at(0x2_0000, &text).unwrap();
    assert_eq!(c.call("UuidFromStringW", &[0x2_0000, 0x2_1000]), 1705);
}
